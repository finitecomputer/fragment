#!/usr/bin/env python3
"""variants.py FILE ENUM…: writes the JSON of an enum whose variants hold a
value, as serde writes one ("externally tagged"), by hand after it, and takes
`std.Json` off its derive. Run from blood/.

`@derive(std.Json)` writes `Key("a")` as `{"key":{"0":"a"}}`; serde writes
`{"key":"a"}` (base/variant.blood). A variant with named fields goes through
a struct of its own, `<Enum><Variant>`. A variant of two values is left to
you: serde writes an array."""
import re, sys

def words(name): return re.findall(r'[A-Z][a-z0-9]*|[A-Z]+(?![a-z])', name)
def camel(name): return name[0].lower() + name[1:]
def snake(name): return re.sub(r'(?<!^)([A-Z])', lambda m: '_' + m[1], name).lower()
STYLES = {None: lambda n: n, 'camelCase': camel, 'snake_case': snake, 'kebab-case': lambda n: snake(n).replace('_', '-'), 'lowercase': str.lower}

path, names = sys.argv[1], sys.argv[2:]
t = open(path).read()
for name in names:
    m = re.search(r'((?:^(?:@|//)[^\n]*\n)+)((?:pub |priv )?)enum ' + name + r' \{\n(.*?)\n\}\n', t, re.S | re.M)
    attrs, vis, body = m.groups()
    style = re.search(r'rename_all: "([^"]+)"', attrs)
    say = STYLES[style[1] if style else None]
    plain = re.sub(r'^\s*(///|//).*$', '', body, flags=re.M)
    writes, reads, helpers = [], [], []
    for v in re.finditer(r'(@std\.Json\(rename: "([^"]+)"\)\s*)?\b([A-Z]\w*)\s*(\(([^()]*(?:\([^()]*\))?[^()]*)\)|\{([^{}]*)\})?\s*(?:,|$)', plain):
        key, variant, held, fields = v[2] or say(v[3]), v[3], v[5], v[6]
        if held is not None:
            if re.search(r',(?![^<(]*[>)])', held): sys.exit(f'{name}.{variant} holds two values: by hand')
            writes.append(f'            .{variant}(x) => js.held("{key}", x, mut out, mut at),')
            reads.append(f'            "{key}" => {name}.{variant}(v.value()?),')
        elif fields is not None:
            fs = [f.strip() for f in fields.replace('\n', ' ').split(',') if f.strip()]
            keys = [re.match(r'(?:@.*\)\s*)?(\w+)\s*:', f)[1] for f in fs]
            inner = f'{name}{variant}'
            helpers.append(f'/// What `{name}.{variant}` holds.\n@derive(std.Json)\npriv struct {inner} {{\n' + ''.join(f'    {f},\n' for f in fs) + '}\n')
            writes.append(f'            .{variant} {{ {", ".join(keys)} }} => js.held("{key}", {inner} {{ {", ".join(k + ": " + k + ".clone()" for k in keys)} }}, mut out, mut at),')
            reads.append(f'            "{key}" => {{\n                let {inner} {{ {", ".join(keys)} }} = v.value<{inner}>()?\n                {name}.{variant} {{ {", ".join(keys)} }}\n            }}')
        else:
            writes.append(f'            .{variant} => js.name("{key}", mut out, mut at),')
            reads.append(f'            "{key}" => {{\n                v.bare()?\n                {name}.{variant}\n            }}')
    impl = f'''
/// As serde writes it: a variant that holds a value is `{{"name": value}}`.
impl std.Json for {name} {{
    fn to_json(x: Self, mut out: [u8], mut at: u64) {{
        match x {{
{chr(10).join(writes)}
        }}
    }}
    fn from_json(bytes: [u8], mut at: u64) -> Self fails {{ std.json.Bad }} {{
        {name}.from_json_at(bytes, mut at, 0)?
    }}
    fn from_json_at(bytes: [u8], mut at: u64, depth: u64) -> Self fails {{ std.json.Bad }} {{
        let v = js.variant(bytes, mut at, depth)?
        match v.name {{
{chr(10).join(reads)}
            _ => fail v.unknown(),
        }}
    }}
    fn absent() -> Self fails {{ std.json.Bad }} {{
        fail js.missing("{name}")
    }}
}}
'''
    kept = re.sub(r'^@std\.Json\([^\n]*\n', '', attrs, flags=re.M)
    kept = re.sub(r'^@derive\((.*)\)\n', lambda d: (lambda ds: f'@derive({", ".join(ds)})\n' if ds else '')([x for x in re.split(r',\s*', d[1]) if x != 'std.Json']), kept, flags=re.M)
    t = t[:m.start()] + kept + t[m.start(2):m.end()] + impl + ('\n' + '\n'.join(helpers) if helpers else '') + t[m.end():]
open(path, 'w').write(t)
