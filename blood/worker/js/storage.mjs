// An object's SQLite (sql.blood) and its transactions (storage.blood), and
// a page of any store's, read at once (values.blood, `texts`).

import { Packer, numbers, texts, unpacked } from "./pack.mjs";
import { FAILED, NONE, jsonOfRows } from "./values.mjs";

/** Thrown into `transactionSync` to have it undo what the callback wrote. */
const ROLLBACK = Symbol("rolled back");

export const storageImports = (function (vm) {
  const { activations } = vm;
  const measured = (make) => {
    try {
      return make();
    } catch (e) {
      activations.current.thrown = e;
      return FAILED;
    }
  };
  /** What `read` packs of a list; none where one of it is odd. */
  const listed = (read) => (list, ptr, len, out, room) => measured(() => {
    const packed = read(vm.value(list), vm.text(ptr, len));
    return packed === null ? NONE : vm.give(packed, out, room);
  });

  return {
    w_texts: listed(texts),
    w_numbers: listed(numbers),
    w_sql_exec: (sql, query, queryLen, binds, bindsLen) => {
      try {
        return vm.handle(vm.value(sql).exec(vm.text(query, queryLen), ...unpacked(vm.memory, binds, bindsLen)));
      } catch (e) {
        activations.current.thrown = e;
        return 0;
      }
    },
    w_sql_rows: (cursor, out, room) => {
      try {
        const rows = vm.value(cursor).toArray();
        return rows.length === 0 ? NONE : vm.give(jsonOfRows(rows), out, room);
      } catch (e) {
        activations.current.thrown = e;
        return FAILED;
      }
    },
    w_sql_raw: (cursor, out, room) => measured(() => {
      const packer = new Packer();
      for (const row of vm.value(cursor).raw()) {
        packer.count(row.length);
        for (const v of row) packer.value(v);
      }
      return vm.give(packer.packed, out, room);
    }),
    w_transaction: (storage, run, env) => {
      const a = activations.current;
      a.held += 1;
      let trap = null;
      try {
        vm.value(storage).transactionSync(() => {
          let good;
          try {
            good = vm.function(run)(0, env);
          } catch (e) {
            // Blood trapped: undo, and let it pass through as what it is
            trap = { e };
            throw e;
          }
          if (good === 0) throw ROLLBACK;
        });
        return 0;
      } catch (e) {
        if (trap) throw trap.e;
        if (e === ROLLBACK) return 0;
        a.thrown = e;
        return FAILED;
      } finally {
        a.held -= 1;
      }
    },
  };
});
