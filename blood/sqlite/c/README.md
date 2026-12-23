# SQLite, as rusqlite bundles it

`sqlite3.c` and `sqlite3.h` are SQLite 3.54.1's, copied unchanged from
`libsqlite3-sys` 0.39.1, which `rusqlite` 0.41.1 pins (the repo's
`Cargo.lock`, `images/Cargo.lock` and `bench/search/Cargo.lock`). SQLite is
in the public domain. `package.blood` builds it with the crate's own flags.
When the pin moves, copy both files again and change the version here and in
`rusqlite_tests.blood`.

    0c657666d819f261cc4007526ad57e1669de9949df7a8ea847aa284a2bf0ee52  sqlite3.c
    d6c84557261893439b341d2e6c35187ae3ea24fbfd843ad94616f72d89242b8c  sqlite3.h

`held.c` is ours: what Blood holds of a connection, a statement or a backup
is a number, never a pointer.
