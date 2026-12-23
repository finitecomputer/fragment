/* What Blood holds of SQLite: numbers, never pointers. A connection, a
 * statement and a backup each have a place in a table, and a number names
 * the place and how many times it was given out, so one used after its end
 * is refused (SQLITE_MISUSE), where Rust's borrows would not compile. */
#include "sqlite3.h"
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum { NONE, DB, STMT, BACKUP };

typedef struct {
  int kind;
  uint32_t gen;
  int uses;       /* calls under way with it */
  void *p;        /* sqlite3, sqlite3_stmt (NULL for no SQL) or sqlite3_backup */
  uint64_t of;    /* a statement's connection, a backup's target */
  int64_t tail;   /* a statement's: where the text after it begins, or 0 */
  int rc;         /* a connection's last failure: its code, offset and words */
  int offset;
  char *says;
  int allow;      /* a connection's authorizer: 1 transactions, 2 savepoints, 4 attach, 8 temp */
  char *pragmas;  /* the PRAGMAs it answers, each ended by a NUL, then one more */
  int lent;       /* a connection a backup writes: nothing else may use it */
  uint64_t from;  /* a backup's source */
} place;

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static place **places;
static uint32_t count, room;

static uint64_t add(int kind, void *p, uint64_t of) {
  uint32_t i;
  uint64_t h = 0;
  pthread_mutex_lock(&lock);
  for (i = 0; i < count && places[i]->kind != NONE; i++) {}
  if (i == count) {
    if (count == room) {
      uint32_t more = room ? room * 2 : 64;
      place **t = realloc(places, more * sizeof *t);
      if (!t) goto out;
      places = t;
      room = more;
    }
    if (!(places[count] = calloc(1, sizeof(place)))) goto out;
    count++;
  }
  place *s = places[i];
  uint32_t gen = s->gen + 1;
  memset(s, 0, sizeof *s);
  s->gen = gen;
  s->kind = kind;
  s->p = p;
  s->of = of;
  s->offset = -1;
  h = ((uint64_t)gen << 32) | (i + 1);
out:
  pthread_mutex_unlock(&lock);
  return h;
}

/* The place `h` names, in use until `give`; NULL when it is gone. */
static place *take(uint64_t h, int kind) {
  uint32_t i = (uint32_t)h;
  place *s = NULL;
  pthread_mutex_lock(&lock);
  if (i > 0 && i <= count && places[i - 1]->gen == (uint32_t)(h >> 32) && places[i - 1]->kind == kind) {
    s = places[i - 1];
    s->uses++;
  }
  pthread_mutex_unlock(&lock);
  return s;
}

static void give(place *s) {
  pthread_mutex_lock(&lock);
  s->uses--;
  pthread_mutex_unlock(&lock);
}

/* Its last use: true when no other call has it, and it is now this one's. */
static int last(place *s) {
  int alone;
  pthread_mutex_lock(&lock);
  alone = s->uses == 1;
  if (alone) s->kind = NONE - 1;
  pthread_mutex_unlock(&lock);
  return alone;
}

static void settle(place *s, int kind) {
  pthread_mutex_lock(&lock);
  if (kind == NONE) {
    free(s->says);
    free(s->pragmas);
    s->says = s->pragmas = NULL;
    s->p = NULL;
  }
  s->kind = kind;
  s->uses--;
  pthread_mutex_unlock(&lock);
}

/* rusqlite's error_from_handle: its words are the connection's own when the
 * failure is its last one. */
static int noted(place *db, int rc, int offset, const char *says) {
  char *copy = strdup(says ? says : "");
  pthread_mutex_lock(&lock);
  free(db->says);
  db->says = copy;
  db->rc = rc;
  db->offset = offset;
  pthread_mutex_unlock(&lock);
  return rc;
}

static int failed(place *db, int rc, int offset) {
  sqlite3 *c = db->p;
  return noted(db, rc, offset, c && sqlite3_errcode(c) == rc ? sqlite3_errmsg(c) : sqlite3_errstr(rc));
}

static int64_t copy_out(const char *from, size_t n, uint8_t *buf, size_t cap) {
  if (n && cap) memcpy(buf, from, n < cap ? n : cap);
  return (int64_t)n;
}

uint64_t held_open(const uint8_t *path, size_t n, int flags) {
  sqlite3 *c = NULL;
  char *name = malloc(n + 1);
  if (!name) return 0;
  memcpy(name, path, n);
  name[n] = 0;
  int rc = sqlite3_open_v2(name, &c, flags | SQLITE_OPEN_EXRESCODE, NULL);
  free(name);
  uint64_t h = add(DB, c, 0);
  if (!h) {
    sqlite3_close(c);
    return 0;
  }
  if (rc == SQLITE_OK) rc = sqlite3_busy_timeout(c, 5000);
  if (rc != SQLITE_OK) {
    place *s = take(h, DB);
    failed(s, rc, -1);
    give(s);
  }
  return h;
}

/* The connection's last failure: 0 after a clean open. */
int held_code(uint64_t h) {
  place *s = take(h, DB);
  if (!s) return SQLITE_MISUSE;
  pthread_mutex_lock(&lock);
  int rc = s->rc;
  pthread_mutex_unlock(&lock);
  give(s);
  return rc;
}

int held_offset(uint64_t h) {
  place *s = take(h, DB);
  if (!s) return -1;
  pthread_mutex_lock(&lock);
  int at = s->offset;
  pthread_mutex_unlock(&lock);
  give(s);
  return at;
}

int64_t held_says(uint64_t h, uint8_t *buf, size_t cap) {
  place *s = take(h, DB);
  if (!s) return -1;
  pthread_mutex_lock(&lock);
  const char *says = s->says ? s->says : "";
  int64_t n = copy_out(says, strlen(says), buf, cap);
  pthread_mutex_unlock(&lock);
  give(s);
  return n;
}

int64_t held_errstr(int rc, uint8_t *buf, size_t cap) {
  const char *says = sqlite3_errstr(rc);
  return copy_out(says, strlen(says), buf, cap);
}

/* Refused, and still open, while a statement or a backup of it is not
 * ended, or another call is under way with it. */
int held_close(uint64_t h) {
  place *s = take(h, DB);
  if (!s) return SQLITE_MISUSE;
  if (!last(s)) {
    noted(s, SQLITE_BUSY, -1, "unable to close due to unfinalized statements or unfinished backups");
    give(s);
    return SQLITE_BUSY;
  }
  int rc = sqlite3_close(s->p);
  if (rc != SQLITE_OK) failed(s, rc, -1);
  settle(s, rc == SQLITE_OK ? NONE : DB);
  return rc;
}

uint64_t held_prepare(uint64_t h, const uint8_t *sql, size_t n) {
  place *s = take(h, DB);
  if (!s) return 0;
  sqlite3_stmt *st = NULL;
  const char *tail = NULL;
  uint64_t made = 0;
  sqlite3_mutex_enter(sqlite3_db_mutex(s->p));
  int rc = s->lent ? SQLITE_MISUSE : n > INT32_MAX ? SQLITE_TOOBIG : sqlite3_prepare_v3(s->p, (const char *)sql, (int)n, 0, &st, &tail);
  if (rc != SQLITE_OK) {
    failed(s, rc, sqlite3_error_offset(s->p));
  } else if (!(made = add(STMT, st, h))) {
    sqlite3_finalize(st);
    failed(s, SQLITE_NOMEM, -1);
  } else {
    place *t = take(made, STMT);
    int64_t at = tail ? (const uint8_t *)tail - sql : 0;
    t->tail = at <= 0 || at >= (int64_t)n ? 0 : at;
    give(t);
  }
  sqlite3_mutex_leave(sqlite3_db_mutex(s->p));
  give(s);
  return made;
}

int64_t held_tail(uint64_t h) {
  place *s = take(h, STMT);
  if (!s) return 0;
  int64_t at = s->tail;
  give(s);
  return at;
}

int held_finalize(uint64_t h) {
  place *s = take(h, STMT);
  if (!s) return SQLITE_MISUSE;
  if (!last(s)) {
    give(s);
    return SQLITE_BUSY;
  }
  sqlite3_finalize(s->p);
  settle(s, NONE);
  return SQLITE_OK;
}

/* A call with a statement, its failure kept on its connection. */
#define WITH(h, call)                                    \
  place *s = take(h, STMT);                              \
  if (!s) return SQLITE_MISUSE;                          \
  int rc = s->p ? (call) : SQLITE_MISUSE;                \
  if (rc != SQLITE_OK && rc != SQLITE_ROW && rc != SQLITE_DONE) { \
    place *db = take(s->of, DB);                         \
    if (db) {                                            \
      failed(db, rc, -1);                                \
      give(db);                                          \
    }                                                    \
  }                                                      \
  give(s);                                               \
  return rc

int held_step(uint64_t h) { WITH(h, sqlite3_step(s->p)); }
int held_reset(uint64_t h) { WITH(h, sqlite3_reset(s->p)); }
int held_bind_null(uint64_t h, int i) { WITH(h, sqlite3_bind_null(s->p, i)); }
int held_bind_int(uint64_t h, int i, int64_t v) { WITH(h, sqlite3_bind_int64(s->p, i, v)); }
int held_bind_real(uint64_t h, int i, double v) { WITH(h, sqlite3_bind_double(s->p, i, v)); }
int held_bind_text(uint64_t h, int i, const uint8_t *v, size_t n) {
  WITH(h, sqlite3_bind_text64(s->p, i, n ? (const char *)v : "", n, SQLITE_TRANSIENT, SQLITE_UTF8));
}
int held_bind_blob(uint64_t h, int i, const uint8_t *v, size_t n) {
  WITH(h, n ? sqlite3_bind_blob64(s->p, i, v, n, SQLITE_TRANSIENT) : sqlite3_bind_zeroblob(s->p, i, 0));
}

/* No SQL (a comment, or nothing) is a statement of no parameters. */
int held_params(uint64_t h) {
  place *s = take(h, STMT);
  if (!s) return -1;
  int n = s->p ? sqlite3_bind_parameter_count(s->p) : 0;
  give(s);
  return n;
}

int held_columns(uint64_t h) {
  place *s = take(h, STMT);
  if (!s) return -1;
  int n = s->p ? sqlite3_column_count(s->p) : 0;
  give(s);
  return n;
}

int held_empty(uint64_t h) {
  place *s = take(h, STMT);
  if (!s) return 1;
  int none = s->p == NULL;
  give(s);
  return none;
}

int64_t held_name(uint64_t h, int i, uint8_t *buf, size_t cap) {
  place *s = take(h, STMT);
  if (!s) return -1;
  const char *name = s->p ? sqlite3_column_name(s->p, i) : NULL;
  int64_t n = name ? copy_out(name, strlen(name), buf, cap) : -1;
  give(s);
  return n;
}

int64_t held_status(uint64_t h, int op) {
  place *s = take(h, STMT);
  if (!s) return -1;
  int64_t n = s->p ? sqlite3_stmt_status(s->p, op, 0) : 0;
  give(s);
  return n;
}

/* The row it is at, each column a byte of its type and 8 of its integer,
 * its real's bits or its length, then the bytes. What the row takes, which
 * is all of it only when `cap` is that much. */
int64_t held_row(uint64_t h, uint8_t *buf, size_t cap) {
  place *s = take(h, STMT);
  if (!s) return -1;
  size_t at = 0;
  /* another task may step it meanwhile */
  sqlite3_mutex *held = s->p ? sqlite3_db_mutex(sqlite3_db_handle(s->p)) : NULL;
  sqlite3_mutex_enter(held);
  int columns = s->p ? sqlite3_data_count(s->p) : 0;
  for (int i = 0; i < columns; i++) {
    int type = sqlite3_column_type(s->p, i);
    int64_t word = 0;
    const void *bytes = NULL;
    size_t n = 0;
    if (type == SQLITE_INTEGER) {
      word = sqlite3_column_int64(s->p, i);
    } else if (type == SQLITE_FLOAT) {
      double v = sqlite3_column_double(s->p, i);
      memcpy(&word, &v, 8);
    } else if (type == SQLITE_TEXT || type == SQLITE_BLOB) {
      bytes = type == SQLITE_TEXT ? (const void *)sqlite3_column_text(s->p, i) : sqlite3_column_blob(s->p, i);
      n = bytes ? (size_t)sqlite3_column_bytes(s->p, i) : 0;
      word = (int64_t)n;
    }
    if (at + 9 + n <= cap) {
      buf[at] = (uint8_t)type;
      for (int b = 0; b < 8; b++) buf[at + 1 + b] = (uint8_t)((uint64_t)word >> (8 * b));
      if (n) memcpy(buf + at + 9, bytes, n);
    }
    at += 9 + n;
  }
  sqlite3_mutex_leave(held);
  give(s);
  return (int64_t)at;
}

/* 0 the rows the last statement changed, 1 all it has, 2 the last row's id,
 * 3 whether no transaction is open. */
int64_t held_count(uint64_t h, int which) {
  place *s = take(h, DB);
  if (!s) return -1;
  int64_t n = which == 0   ? sqlite3_changes64(s->p)
              : which == 1 ? sqlite3_total_changes64(s->p)
              : which == 2 ? sqlite3_last_insert_rowid(s->p)
                           : sqlite3_get_autocommit(s->p);
  give(s);
  return n;
}

int held_busy_timeout(uint64_t h, int ms) {
  place *s = take(h, DB);
  if (!s) return SQLITE_MISUSE;
  int rc = sqlite3_busy_timeout(s->p, ms);
  if (rc != SQLITE_OK) failed(s, rc, -1);
  give(s);
  return rc;
}

static int authorized(void *of, int action, const char *a, const char *b, const char *c, const char *d) {
  place *s = of;
  (void)b, (void)c, (void)d;
  switch (action) {
    case SQLITE_PRAGMA:
      for (const char *p = s->pragmas; p && *p; p += strlen(p) + 1) {
        if (a && sqlite3_stricmp(a, p) == 0) return SQLITE_OK;
      }
      return SQLITE_DENY;
    case SQLITE_TRANSACTION:
      return s->allow & 1 ? SQLITE_OK : SQLITE_DENY;
    case SQLITE_SAVEPOINT:
      return s->allow & 2 ? SQLITE_OK : SQLITE_DENY;
    case SQLITE_ATTACH:
    case SQLITE_DETACH:
      return s->allow & 4 ? SQLITE_OK : SQLITE_DENY;
    case SQLITE_CREATE_TEMP_INDEX:
    case SQLITE_CREATE_TEMP_TABLE:
    case SQLITE_CREATE_TEMP_TRIGGER:
    case SQLITE_CREATE_TEMP_VIEW:
    case SQLITE_DROP_TEMP_INDEX:
    case SQLITE_DROP_TEMP_TABLE:
    case SQLITE_DROP_TEMP_TRIGGER:
    case SQLITE_DROP_TEMP_VIEW:
      return s->allow & 8 ? SQLITE_OK : SQLITE_DENY;
  }
  return SQLITE_OK;
}

/* `pragmas`: each name ended by a NUL. */
int held_allow(uint64_t h, int allow, const uint8_t *pragmas, size_t n) {
  place *s = take(h, DB);
  if (!s) return SQLITE_MISUSE;
  char *names = calloc(1, n + 1);
  if (!names) {
    give(s);
    return SQLITE_NOMEM;
  }
  if (n) memcpy(names, pragmas, n);
  sqlite3_mutex_enter(sqlite3_db_mutex(s->p));
  char *old = s->pragmas;
  s->pragmas = names;
  s->allow = allow;
  int rc = sqlite3_set_authorizer(s->p, authorized, s);
  free(old);
  sqlite3_mutex_leave(sqlite3_db_mutex(s->p));
  if (rc != SQLITE_OK) failed(s, rc, -1);
  give(s);
  return rc;
}

/* 0 when it does not start: the target's failure says why. Both are in use
 * until it is finished, so neither closes under it. */
uint64_t held_backup(uint64_t from, const uint8_t *name, size_t n, uint64_t to) {
  char schema[128];
  if (n >= sizeof schema) return 0;
  memcpy(schema, name, n);
  schema[n] = 0;
  place *a = take(from, DB);
  if (!a) return 0;
  place *b = take(to, DB);
  if (!b) {
    give(a);
    return 0;
  }
  uint64_t h = 0;
  sqlite3_mutex_enter(sqlite3_db_mutex(b->p));
  sqlite3_backup *p = b->lent ? NULL : sqlite3_backup_init(b->p, "main", a->p, schema);
  if (!p) {
    failed(b, b->lent ? SQLITE_MISUSE : sqlite3_errcode(b->p), -1);
  } else if (!(h = add(BACKUP, p, to))) {
    sqlite3_backup_finish(p);
    failed(b, SQLITE_NOMEM, -1);
  } else {
    place *s = take(h, BACKUP);
    s->from = from;
    give(s);
    b->lent = 1;
  }
  sqlite3_mutex_leave(sqlite3_db_mutex(b->p));
  if (!h) {
    give(b);
    give(a);
  }
  return h;
}

int held_backup_step(uint64_t h, int pages) {
  place *s = take(h, BACKUP);
  if (!s) return SQLITE_MISUSE;
  int rc = sqlite3_backup_step(s->p, pages);
  if (rc != SQLITE_OK && rc != SQLITE_DONE && rc != SQLITE_BUSY && rc != SQLITE_LOCKED) {
    place *db = take(s->of, DB);
    if (db) {
      failed(db, rc, -1);
      give(db);
    }
  }
  give(s);
  return rc;
}

/* 0 the pages left, 1 all of them, as of its last step. */
int held_backup_count(uint64_t h, int which) {
  place *s = take(h, BACKUP);
  if (!s) return -1;
  int n = which == 0 ? sqlite3_backup_remaining(s->p) : sqlite3_backup_pagecount(s->p);
  give(s);
  return n;
}

int held_backup_finish(uint64_t h) {
  place *s = take(h, BACKUP);
  if (!s) return SQLITE_MISUSE;
  if (!last(s)) {
    give(s);
    return SQLITE_BUSY;
  }
  int rc = sqlite3_backup_finish(s->p);
  /* the two it has held since it began */
  place *a = take(s->from, DB), *b = take(s->of, DB);
  settle(s, NONE);
  sqlite3_mutex_enter(sqlite3_db_mutex(b->p));
  b->lent = 0;
  sqlite3_mutex_leave(sqlite3_db_mutex(b->p));
  give(b);
  give(b);
  give(a);
  give(a);
  return rc;
}

/* How many connections are open. */
int held_open_now(void) {
  int n = 0;
  pthread_mutex_lock(&lock);
  for (uint32_t i = 0; i < count; i++) n += places[i]->kind == DB;
  pthread_mutex_unlock(&lock);
  return n;
}

int held_version(void) { return sqlite3_libversion_number(); }
