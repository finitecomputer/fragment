// Values Blood keeps across calls (cells.blood): Blood has the values, in
// one slab a type; the host knows which slab is whose and which slot is
// free, and has each value dropped when its event, or its object, is over.

class Slab {
  constructor(raw, forget) {
    this.raw = raw;
    this.forget = forget;
    this.free = [];
    this.cells = new Map();
  }
}

class Cell {
  owner = null;

  constructor(vm, slab, at) {
    this.vm = vm;
    this.slab = slab;
    this.at = at;
  }

  /** Has Blood drop the value, and gives the slot back. */
  letGo() {
    this.vm.system(() => this.slab.forget(this.slab.raw, this.at));
    this.vacate();
  }

  vacate() {
    this.slab.cells.delete(this.at);
    this.slab.free.push(this.at);
  }
}

export const cellImports = (function (vm) {
  const byForget = new Map();
  const byRaw = new Map();
  const locals = new Map();
  let making = null;

  const cell = (raw, at) => {
    const found = byRaw.get(raw)?.cells.get(at);
    if (!found) throw new Error("a RefCell of an event that is over: `keep` one that outlives its event");
    return found;
  };

  return {
    // the function that forgets a type's value names the type
    w_slab: (forget, _env) => {
      making = forget;
      return byForget.get(forget)?.raw ?? 0n;
    },
    w_slab_set: (raw) => {
      const slab = new Slab(raw, vm.function(making));
      byForget.set(making, slab);
      byRaw.set(raw, slab);
    },
    w_slab_slot: (raw, len) => {
      const slab = byRaw.get(raw);
      const at = slab.free.pop() ?? len;
      const one = new Cell(vm, slab, at);
      slab.cells.set(at, one);
      vm.owned().own(one);
      return at;
    },
    w_slab_drop: (raw, at) => {
      const one = cell(raw, at);
      one.owner?.things?.delete(one);
      one.vacate();
    },
    w_slab_keep: (raw, at) => vm.keep(cell(raw, at)),
    w_local: (ptr, len, words) => {
      const one = locals.get(vm.text(ptr, len));
      if (!one) return 0;
      const at = words >>> 0;
      const to = vm.memory.view(at, 12);
      to.setBigUint64(at, one.slab.raw, true);
      to.setUint32(at + 8, one.at, true);
      return 1;
    },
    w_local_set: (ptr, len, raw, at) => {
      const one = cell(raw, at);
      vm.isolate.own(one);
      locals.set(vm.text(ptr, len), one);
    },
  };
});
