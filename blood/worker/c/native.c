// What host.blood declares, for a native build: written by native.py.
// There is no Workers runtime there, so each stops the program.
#include <stdio.h>
#include <stdlib.h>

static void none(const char *name) {
    fprintf(stderr, "%s: the Workers runtime is not here, a native test cannot ask it\n", name);
    abort();
}

void w_resumed(void) { none("w_resumed"); }
void w_taken(void) { none("w_taken"); }
void w_serve(void) { none("w_serve"); }
void w_event_count(void) { none("w_event_count"); }
void w_event(void) { none("w_event"); }
void w_event_task(void) { none("w_event_task"); }
void w_answer(void) { none("w_answer"); }
void w_refuse(void) { none("w_refuse"); }
void w_join_wait(void) { none("w_join_wait"); }
void w_race_wait(void) { none("w_race_wait"); }
void w_task(void) { none("w_task"); }
void w_sleep_wait(void) { none("w_sleep_wait"); }
void w_lock_new(void) { none("w_lock_new"); }
void w_lock_wait(void) { none("w_lock_wait"); }
void w_lock_try(void) { none("w_lock_try"); }
void w_lock_free(void) { none("w_lock_free"); }
void w_lock_keep(void) { none("w_lock_keep"); }
void w_lock_forget(void) { none("w_lock_forget"); }
void w_signal_new(void) { none("w_signal_new"); }
void w_signal_raise(void) { none("w_signal_raise"); }
void w_signal_wait(void) { none("w_signal_wait"); }
void w_signal_keep(void) { none("w_signal_keep"); }
void w_callback(void) { none("w_callback"); }
void w_slab(void) { none("w_slab"); }
void w_slab_set(void) { none("w_slab_set"); }
void w_slab_slot(void) { none("w_slab_slot"); }
void w_slab_drop(void) { none("w_slab_drop"); }
void w_slab_keep(void) { none("w_slab_keep"); }
void w_local(void) { none("w_local"); }
void w_local_at(void) { none("w_local_at"); }
void w_local_set(void) { none("w_local_set"); }
void w_console(void) { none("w_console"); }
void w_broken(void) { none("w_broken"); }
void w_now(void) { none("w_now"); }
void w_random(void) { none("w_random"); }
void w_js_text(void) { none("w_js_text"); }
void w_js_number(void) { none("w_js_number"); }
void w_js_bytes(void) { none("w_js_bytes"); }
void w_js_object(void) { none("w_js_object"); }
void w_js_array(void) { none("w_js_array"); }
void w_js_error(void) { none("w_js_error"); }
void w_js_global(void) { none("w_js_global"); }
void w_js_get(void) { none("w_js_get"); }
void w_js_at(void) { none("w_js_at"); }
void w_js_set(void) { none("w_js_set"); }
void w_js_push(void) { none("w_js_push"); }
void w_js_length(void) { none("w_js_length"); }
void w_js_call(void) { none("w_js_call"); }
void w_js_apply(void) { none("w_js_apply"); }
void w_js_new(void) { none("w_js_new"); }
void w_js_await_wait(void) { none("w_js_await_wait"); }
void w_js_call_wait(void) { none("w_js_call_wait"); }
void w_js_kind(void) { none("w_js_kind"); }
void w_js_is(void) { none("w_js_is"); }
void w_js_same(void) { none("w_js_same"); }
void w_js_number_of(void) { none("w_js_number_of"); }
void w_js_text_of(void) { none("w_js_text_of"); }
void w_js_bytes_of(void) { none("w_js_bytes_of"); }
void w_js_said(void) { none("w_js_said"); }
void w_js_parse(void) { none("w_js_parse"); }
void w_js_json(void) { none("w_js_json"); }
void w_js_list(void) { none("w_js_list"); }
void w_js_thrown(void) { none("w_js_thrown"); }
void w_js_free(void) { none("w_js_free"); }
void w_js_keep(void) { none("w_js_keep"); }
void w_text_at(void) { none("w_text_at"); }
void w_text_said(void) { none("w_text_said"); }
void w_tell(void) { none("w_tell"); }
void w_body_wait(void) { none("w_body_wait"); }
void w_reader(void) { none("w_reader"); }
void w_read_wait(void) { none("w_read_wait"); }
void w_pipe(void) { none("w_pipe"); }
void w_joined(void) { none("w_joined"); }
void w_pipe_send(void) { none("w_pipe_send"); }
void w_pipe_ready_wait(void) { none("w_pipe_ready_wait"); }
void w_pipe_end(void) { none("w_pipe_end"); }
void w_sql_exec(void) { none("w_sql_exec"); }
void w_sql_rows(void) { none("w_sql_rows"); }
void w_sql_raw(void) { none("w_sql_raw"); }
void w_transaction(void) { none("w_transaction"); }
void w_socket_events(void) { none("w_socket_events"); }
void w_socket_next_wait(void) { none("w_socket_next_wait"); }
