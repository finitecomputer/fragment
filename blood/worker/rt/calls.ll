; The functions of Blood's runtime that text.c and items.c stand in for: each
; as the program calls it, and what it calls instead. runtime.py gives a shard's
; own of these names (`std.rt.` before them, and a number after) these bodies,
; and fails where one no longer takes or gives what it does here.

%Text = type { ptr, i32, i64, i64 }

declare hidden void @__blood_text(ptr, ptr, i64, i64)
declare hidden void @__blood_text_push(ptr, ptr, i64, i64)
declare hidden void @__blood_text_slice(ptr, ptr, i64, i64, i32, i64)
declare hidden void @__blood_text_clone(ptr, i64, i64, i64)
declare hidden void @__blood_text_drop(i64, i64)
declare hidden i32 @__blood_items(i64, i64, i64)
declare hidden i32 @__blood_items_zeroed(i64, i64, i64)
declare hidden i64 @__blood_items_grow(ptr, i64, i64, i64, i64)
declare hidden i64 @__blood_items_resize(ptr, i64, i64, i64, i64, i64)
declare hidden i64 @__blood_items_copy(ptr, i64, i64, i64, i64)
declare hidden void @__blood_items_drop(ptr)

define { ptr, i32, i64, i64 } @str_copy_bytes(i64 %from, i64 %n, i64 %site) {
  %out = alloca { ptr, i32, i64, i64 }, align 8
  %p = inttoptr i64 %from to ptr
  call void @__blood_text(ptr %out, ptr %p, i64 %n, i64 %site)
  %text = load { ptr, i32, i64, i64 }, ptr %out, align 8
  ret { ptr, i32, i64, i64 } %text
}

define { ptr, i32, i64, i64 } @str_push_slow_place(i64 %place, i64 %from, i64 %n, i64 %site) {
  %s = inttoptr i64 %place to ptr
  %p = inttoptr i64 %from to ptr
  call void @__blood_text_push(ptr %s, ptr %p, i64 %n, i64 %site)
  %text = load { ptr, i32, i64, i64 }, ptr %s, align 8
  ret { ptr, i32, i64, i64 } %text
}

define { ptr, i32, i64, i64 } @str_push_bytes(i64 %place, i64 %from, i64 %n, i64 %site) {
  %s = inttoptr i64 %place to ptr
  %p = inttoptr i64 %from to ptr
  call void @__blood_text_push(ptr %s, ptr %p, i64 %n, i64 %site)
  %text = load { ptr, i32, i64, i64 }, ptr %s, align 8
  ret { ptr, i32, i64, i64 } %text
}

define { ptr, i32, i64, i64 } @str_slice_v2(ptr %s, i64 %start, i64 %end, i1 %view, i64 %site) {
  %out = alloca { ptr, i32, i64, i64 }, align 8
  %v = zext i1 %view to i32
  call void @__blood_text_slice(ptr %out, ptr %s, i64 %start, i64 %end, i32 %v, i64 %site)
  %text = load { ptr, i32, i64, i64 }, ptr %out, align 8
  ret { ptr, i32, i64, i64 } %text
}

define { i64, i64, i64 } @str_clone_val(i64 %at, i64 %len, i64 %cap) {
  %out = alloca { i64, i64, i64 }, align 8
  call void @__blood_text_clone(ptr %out, i64 %at, i64 %len, i64 %cap)
  %text = load { i64, i64, i64 }, ptr %out, align 8
  ret { i64, i64, i64 } %text
}

define i8 @str_free_val(i64 %at, i64 %cap) {
  call void @__blood_text_drop(i64 %at, i64 %cap)
  ret i8 0
}

define i64 @buf_alloc_checked_aligned(i64 %count, i64 %item, i64 %align, i64 %site) {
  %at = call i32 @__blood_items(i64 %count, i64 %item, i64 %site)
  %block = zext i32 %at to i64
  ret i64 %block
}

define i64 @buf_alloc_zeroed_buf(i64 %count, i64 %item, i64 %site) {
  %at = call i32 @__blood_items_zeroed(i64 %count, i64 %item, i64 %site)
  %block = zext i32 %at to i64
  ret i64 %block
}

define i64 @buf_alloc_zeroed_buf_aligned(i64 %count, i64 %item, i64 %align, i64 %site) {
  %at = call i32 @__blood_items_zeroed(i64 %count, i64 %item, i64 %site)
  %block = zext i32 %at to i64
  ret i64 %block
}

define { i64, i64 } @buf_grow_val(i64 %from, i64 %len, i64 %cap, i64 %item, i64 %site) {
  %p = inttoptr i64 %from to ptr
  %both = call i64 @__blood_items_grow(ptr %p, i64 %len, i64 %cap, i64 %item, i64 %site)
  %block = and i64 %both, 4294967295
  %room = lshr i64 %both, 32
  %one = insertvalue { i64, i64 } poison, i64 %block, 0
  %two = insertvalue { i64, i64 } %one, i64 %room, 1
  ret { i64, i64 } %two
}

define { i64, i64 } @buf_grow_val_aligned(i64 %from, i64 %len, i64 %cap, i64 %item, i64 %align, i64 %site) {
  %p = inttoptr i64 %from to ptr
  %both = call i64 @__blood_items_grow(ptr %p, i64 %len, i64 %cap, i64 %item, i64 %site)
  %block = and i64 %both, 4294967295
  %room = lshr i64 %both, 32
  %one = insertvalue { i64, i64 } poison, i64 %block, 0
  %two = insertvalue { i64, i64 } %one, i64 %room, 1
  ret { i64, i64 } %two
}

; `%bytes`: these are bytes, `%used` of them written, and all that there will be
; room for count as items. Otherwise `%used` is the size of an item.
define { i64, i64, i64 } @buf_regrow_u8_val_aligned(i64 %from, i64 %len, i64 %cap, i64 %used, i64 %target, i1 %bytes, i64 %align, i64 %site) {
  %p = inttoptr i64 %from to ptr
  %item = select i1 %bytes, i64 1, i64 %used
  %all = mul i64 %len, %used
  %keep = select i1 %bytes, i64 %used, i64 %all
  %wanted = select i1 %bytes, i64 %target, i64 %len
  %none = icmp eq i64 %target, 0
  %count = select i1 %none, i64 1, i64 %target
  %both = call i64 @__blood_items_resize(ptr %p, i64 %cap, i64 %keep, i64 %count, i64 %item, i64 %site)
  %block = and i64 %both, 4294967295
  %room = lshr i64 %both, 32
  %now = call i64 @llvm.umin.i64(i64 %wanted, i64 %room)
  %one = insertvalue { i64, i64, i64 } poison, i64 %block, 0
  %two = insertvalue { i64, i64, i64 } %one, i64 %now, 1
  %three = insertvalue { i64, i64, i64 } %two, i64 %room, 2
  ret { i64, i64, i64 } %three
}

define { i64, i64, i64 } @buf_regrow_u8_val(i64 %from, i64 %len, i64 %cap, i64 %used, i64 %target, i1 %bytes, i64 %site) {
  %p = inttoptr i64 %from to ptr
  %item = select i1 %bytes, i64 1, i64 %used
  %all = mul i64 %len, %used
  %keep = select i1 %bytes, i64 %used, i64 %all
  %wanted = select i1 %bytes, i64 %target, i64 %len
  %none = icmp eq i64 %target, 0
  %count = select i1 %none, i64 1, i64 %target
  %both = call i64 @__blood_items_resize(ptr %p, i64 %cap, i64 %keep, i64 %count, i64 %item, i64 %site)
  %block = and i64 %both, 4294967295
  %room = lshr i64 %both, 32
  %now = call i64 @llvm.umin.i64(i64 %wanted, i64 %room)
  %one = insertvalue { i64, i64, i64 } poison, i64 %block, 0
  %two = insertvalue { i64, i64, i64 } %one, i64 %now, 1
  %three = insertvalue { i64, i64, i64 } %two, i64 %room, 2
  ret { i64, i64, i64 } %three
}

; A number no vector has room for says that this is no vector but a box: its
; own function has that.
define { i64, i64, i64 } @buf_copy_val_aligned(i64 %from, i64 %count, i64 %len, i64 %item, i64 %align, i64 %site) {
  %box = icmp ugt i64 %count, 281474976710655
  br i1 %box, label %boxed, label %copied
boxed:
  %same = call fastcc { i64, i64, i64 } @ITSELF(i64 %from, i64 %count, i64 %len, i64 %item, i64 %align, i64 %site)
  ret { i64, i64, i64 } %same
copied:
  %p = inttoptr i64 %from to ptr
  %both = call i64 @__blood_items_copy(ptr %p, i64 %count, i64 %len, i64 %item, i64 %site)
  %block = and i64 %both, 4294967295
  %room = lshr i64 %both, 32
  %nothing = icmp eq i64 %from, 0
  %sized = icmp ne i64 %item, 0
  %no = and i1 %nothing, %sized
  %most = call i64 @llvm.umin.i64(i64 %len, i64 %room)
  %now = select i1 %no, i64 0, i64 %most
  %one = insertvalue { i64, i64, i64 } poison, i64 %block, 0
  %two = insertvalue { i64, i64, i64 } %one, i64 %now, 1
  %three = insertvalue { i64, i64, i64 } %two, i64 %room, 2
  ret { i64, i64, i64 } %three
}

define i8 @buf_free_sized(i64 %block, i64 %cap, i64 %item) {
  %p = inttoptr i64 %block to ptr
  call void @__blood_items_drop(ptr %p)
  ret i8 0
}
