"""What waits.py shows of a module, and that it says no to all it cannot show.

    python3 blood/worker/test/waits_test.py
"""
import os, sys, unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import waits

SLEEP, RESUMED, NOW = 0, 1, 2  # the imports
GET, SET, CONST, DROP, END = 0x20, 0x21, 0x41, 0x1A, 0x0B
AT_ONCE = [waits.CALL, SLEEP, waits.CALL, RESUMED, END]


def counted(items):
    return bytes([len(items)]) + b"".join(items)


def section(kind, body):
    return bytes([kind, len(body)]) + body


def module(*functions, extra=()):
    """One whose functions are these bytes, with no locals."""
    imports = counted([b"\x03env" + bytes([len(name)]) + name + b"\0\0" for name in (b"w_sleep_wait", b"w_resumed", b"w_now")])
    code = counted([bytes([len(f) + 1, 0]) + bytes(f) for f in functions])
    parts = {waits.IMPORT: imports, waits.CODE: code, **dict(extra)}
    return b"\0asm\1\0\0\0" + b"".join(section(kind, parts[kind]) for kind in sorted(parts))


class Shown(unittest.TestCase):
    def no(self, why, *functions, extra=()):
        with self.assertRaisesRegex(waits.NotShown, why):
            waits.show(module(*functions, extra=extra))

    def test_resumed_at_once(self):
        waits.show(module(AT_ONCE, [waits.CALL, NOW, SET, 0, END], AT_ONCE))
        self.assertTrue(waits.resumed_at_once(module(AT_ONCE)))

    def test_something_between(self):
        # a result put in a frame, or only aside; another call; the end
        for between in ([0x36, 2, 0], [SET, 0, GET, 0], [waits.CALL, NOW]):
            self.no("between w_sleep_wait and w_resumed", AT_ONCE, [waits.CALL, SLEEP, *between, waits.CALL, RESUMED, END])
        self.no("between w_sleep_wait and w_resumed", [waits.CALL, SLEEP, END])
        self.no("between w_sleep_wait and w_resumed", [waits.CALL, SLEEP, waits.CALL, SLEEP, waits.CALL, RESUMED, END])

    def test_a_block_that_ends_between(self):
        self.no("between w_sleep_wait and w_resumed", [0x02, 0x7F, waits.CALL, SLEEP, END, waits.CALL, RESUMED, END])

    def test_through_a_table(self):
        table = lambda index: {waits.ELEMENT: counted([bytes([0, CONST, 1, END, 1, index])])}.items()
        waits.show(module(AT_ONCE, extra=table(3)))
        self.no("in a table", AT_ONCE, extra=table(SLEEP))
        self.no("a kind this does not know", AT_ONCE, extra={waits.ELEMENT: counted([bytes([5, 0x70, 0])])}.items())
        self.no("handed on", AT_ONCE, [waits.REF_FUNC, SLEEP, DROP, END])

    def test_exported(self):
        self.no("exported", AT_ONCE, extra={waits.EXPORT: counted([bytes([1, 0x61, 0, SLEEP])])}.items())

    def test_what_it_does_not_know(self):
        # a call in the place of a return, a caught exception, atomics
        for op in (0x12, 0x15, 0x1F, 0x08, 0xFE):
            self.no("does not know", AT_ONCE, [op, SLEEP, END])
        self.no("does not know", AT_ONCE, [0xFC, 30, END])
        self.assertFalse(waits.resumed_at_once(module([0xFE, END])))
        self.assertFalse(waits.resumed_at_once(module(AT_ONCE)[:-3]))

    def test_never_resumed(self):
        nobody = module([waits.CALL, SLEEP, DROP, END]).replace(b"w_resumed", b"w_another")
        self.assertFalse(waits.resumed_at_once(nobody))


if __name__ == "__main__":
    unittest.main(verbosity=0)
