#!/usr/bin/env python3
"""The second pass over the drafts: the outside names (std, anyhow, serde_json,
reqwest's Url, base64 …) as this workspace's packages spell them. From
`blood/`: python3 e2e/tools/pass2.py [FILE…]"""
import glob, os, re, sys
sys.path.insert(0, os.path.dirname(__file__))
from text import Text, back, swap, calls, steps

NAMES = [
    (r'\bstd\.time\.Duration\.from_secs(?=\()', 'os.secs'),
    (r'\bstd\.time\.Duration\.from_millis(?=\()', 'os.ms'),
    (r'\bstd\.time\.Duration\.ZERO\b', '0u64'),
    (r'\bstd\.time\.Instant\.now\(\)', 'clock.now()'),
    (r'\bstd\.time\.(Duration|Instant)\b(?!\.)', 'u64'),
    (r'\bstd\.thread\.sleep(?=\()', 'e2e.sleep'),
    (r'\bstd\.path\.PathBuf\.new\(\)', '""'),
    (r'\bstd\.path\.(PathBuf|Path)\b(?!\.)', 'str'),
    (r'\bstd\.fs\.(read|read_to_string|create_dir_all|create_dir|remove_dir_all|remove_dir|remove_file|copy|rename|read_dir|metadata|symlink_metadata)(?=\()', r'files.\1'),
    (r'\bstd\.fs\.write(?=\()', 'files.write_text'),
    (r'\bfiles\.write_text(\([^,\n]*, b")', r'files.write\1'),
    (r'\bstd\.fs\.File\.create(?=\()', 'files.create'),
    (r'\bstd\.fs\.OpenOptions\.new\(\)', 'files.how()'),
    (r'\bstd\.os\.unix\.fs\.symlink(?=\()', 'files.symlink'),
    (r'\bstd\.env\.temp_dir\(\)', 'os.temp_dir()'),
    (r'\bstd\.process\.id\(\)', 'os.pid()'),
    (r'\bstd\.process\.exit(?=\()', 'os.exit'),
    (r'\bstd\.process\.Command\.new(?=\()', 'proc.Command.new'),
    (r'\bstd\.process\.Stdio\.(piped|null|inherit)\(\)', lambda m: 'proc.Stdio.' + m.group(1).capitalize()),
    (r'\bstd\.process\.(Command|Output|Stdio)\b(?!\.)', r'proc.\1'),
    (r'\bstd\.process\.Child\b', 'child.Child'),
    (r'\bstd\.net\.SocketAddr\b', 'std.sys.SocketAddr'),
    (r'\bstd\.net\.TcpStream\b(?!\.)', 'net.Stream'),
    (r'\bstd\.net\.TcpListener\b(?!\.)', 'net.Listener'),
    (r'\bbase64\.engine\.general_purpose\.STANDARD\.(encode|decode)(?=\()', r'base64.\1'),
    (r'\bbase64\.engine\.general_purpose\.URL_SAFE_NO_PAD\.(encode|decode)(?=\()', r'base64.\1_url'),
    (r'\breqwest\.Url\.parse(?=\()', 'base.url'),
    (r'\breqwest\.Url\b(?!\.)', 'std.url.Url'),
    (r'\bstd\.json\.decode_bytes(?=[<(])', 'js.decode_bytes'),
    (r'\bstd\.json\.decode(?=[<(])', 'js.decode'),
    (r'\bserde_json\.to_vec(?=\()', 'js.bytes_of'),
    (r'\bserde_json\.to_vec_pretty(?=\()', 'js.pretty_bytes'),
    (r'\bserde_json\.to_string_pretty(?=\()', 'e2e.pretty'),
    (r'\bserde_json\.Map\.new\(\)', 'sorted.Map.new()'),
    (r'\bserde_json\.Value\.Object\((\w+(?:\.clone\(\))?)\)', r'js.obj(\1.pairs())'),
    (r'\bserde_json\.Value\.Object(?=\))', '{ m => js.obj(m.pairs()) }'),
    (r'\bserde_json\.Value\.from(?=\()', 'js.of'),
    (r'\bserde_json\.Value\.(is_null|as_str|as_f64|as_u64|as_array|clone)(?=[,)])', r'{ v => v.\1() }'),
    (r'\bserde_json\.Value\.to_string(?=[,)])', '{ v => std.json.encode(v) }'),
    (r'\bserde_json\.Value\b(?!\.)', 'std.json.Value'),
    (r'\bserde_json\.json(?=\()', 'json'),
    (r'\bString\.from_utf8_lossy(?=\()', 'std.text.from_utf8_lossy'),
    (r'\bString\.from\(("[^"$\\]*")\)', r'\1'),
    (r'\bString\.new\(\)', '""'),
    (r'\bString\.as_str(?=[,)])', '{ x => x }'),
    (r'\b(?:str|ToString|u16)\.to_string(?=[,)])', '{ x => "$x" }'),
    (r'\bString\.len(?=[,)])', '{ x => x.len() }'),
    (r'\bVec\.(len|is_empty)(?=[,)])', r'{ x => x.\1() }'),
    (r'\bVec\.as_slice(?=[,)])', '{ x => x }'),
    (r'\bOption\.is_some(?=[,)])', '{ x => x.is_some() }'),
    (r'\bString\.with_capacity\([^()]*(?:\(\))?\)', '""'),
    (r'\bVec\.with_capacity\([^()]*(?:\(\))?\)', '[]'),
    (r'\bString\b(?=[,>)\]])', 'str'),
    (r'\busize\.MAX\b', 'u64.MAX'),
    (r'\bf64\.total_cmp\b', 'nums.total_cmp'),
    (r'\banyhow\.Error\.msg\((\w+)\)', r'base.oops("$\1")'),
    (r'\banyhow\.Error\.msg(?=[,)])', '{ e => base.oops("$e") }'),
    (r'\banyhow\.Error\b(?!\.)', 'base.Oops'),
    (r'\banyhow\.Result\.ok(?=\))', '{ r => r.ok() }'),
    (r'\bchar\.is_ascii_digit(?=[,)])', '{ c => std.text.is_ascii_digit(c) }'),
    (r'\bstd\.panic\.Location\.caller\(\)', '"(its place is not known here)"'),
    (r'\bfragment_identity_door\.', 'fragment.identity_door.'),
    (r'\bfragment_templates\.', 'fragment.templates.'),
    (r'\bfragment_csp\b', 'fragment.csp'),
    (r'\bstd\.str\.from_utf8(?=\()', 'std.text.from_utf8'),
    (r'\bstd\.mem\.size_of<u16>\(\)', '2'),
    (r'\bos\.name\(\) == "macos"', 'e2e.on_macos()'),
    (r'\bos\.name\(\) != "linux"', 'e2e.on_macos()'),
    (r'\bstd\.crypto\.sha256\b(?=\()', 'std.crypto.sha256'),
    (r'\bsha2\.(?:Digest|Sha256)\.digest(?=\()', 'std.crypto.sha256'),
]


def mend(s):
    for a, b in NAMES: s = swap(s, a, b)
    # what the clock says since 1970
    s = re.sub(r'base\.must\(std\.time\.SystemTime\.now\(\)\.duration_since\(std\.time\.UNIX_EPOCH\), "clock after 1970"\)', 'e2e.wall()', s)
    s = re.sub(r'std\.time\.SystemTime\.now\(\)\.duration_since\(std\.time\.UNIX_EPOCH\)\?', 'e2e.wall()', s)
    s = re.sub(r'\(?std\.time\.SystemTime\.now\(\)\.duration_since\(std\.time\.UNIX_EPOCH\)\.map\(\{ d => d\.as_secs\(\)\.to_i64\(\) \}\) \?\? 0\)', 'e2e.wall().as_secs().to_i64()', s)
    s = re.sub(r'std\.time\.SystemTime\.now\(\)\.duration_since\(std\.time\.UNIX_EPOCH\)\.map_or\(0, \{ d => d\.as_millis\(\)\.to_i64\(\) \}\)', 'e2e.wall().as_millis().to_i64()', s)
    # printing
    def printed(m, a):
        if len(a) != 1: return None
        x = a[0]
        return f'os.line({x[:-3]}")' if x.endswith('\\n"') else f'e2e.print({x})'
    s = calls(s, r'\bstd\.sys\.Stdio\.write_out', printed)
    s = calls(s, r'\bstd\.sys\.Stdio\.eprintln', lambda m, a: f'os.warn({a[0]})')
    s = re.sub(r'(\b(?:os\.line|e2e\.print)\((?:[^()"\n]|"(?:[^"\\\n]|\\.)*"|\((?:[^()"\n]|"(?:[^"\\\n]|\\.)*"|\([^()\n]*\))*\))*\))\?', r'\1', s)
    # the environment
    s = calls(s, r'\(try std\.sys\.Env\.var', lambda m, a: None)
    s = re.sub(r'\(try std\.sys\.Env\.var\(([^()]*)\)\)\.ok\(\)', r'os.env(\1)', s)
    s = calls(s, r'\bstd\.env\.var_os', lambda m, a: f'os.env({a[0]})')
    # paths are texts
    s = calls(s, r'\bstd\.path\.(?:PathBuf\.from|Path\.new)', lambda m, a: a[0] if re.fullmatch(r'"[^"]*"|\w+', a[0]) else f'({a[0]})')
    s = calls(s, r'\bstd\.fs\.set_permissions', lambda m, a: f'files.set_mode({a[0]}, {re.search(r"0o[0-7]+", a[1]).group(0)})' if len(a) == 2 and re.search(r'from_mode\(0o[0-7]+\)', a[1]) else None)
    for n in ('display', 'to_path_buf', 'to_string_lossy'):
        s = steps(s, n, lambda r, a: (r if a == [] and n == 'display' else r + '.clone()') if a == [] else None)
    # spans of time are nanoseconds
    s = steps(s, 'elapsed', lambda r, a: f'e2e.since({r})' if a == [] and re.fullmatch(r'[\w.]+', r) else None)
    for n, f in (('as_millis', 'millis'), ('as_secs', 'seconds'), ('as_secs_f64', 'seconds_f64'), ('as_secs_f32', 'seconds_f64'), ('as_micros', 'micros'), ('as_nanos', None), ('subsec_millis', 'subsec_millis')):
        s = steps(s, n, lambda r, a: (f'e2e.{f}({r})' if f else r) if a == [] else None)
    s = swap(s, r'(e2e\.(?:millis|seconds|micros)\([^()\n]*(?:\([^()\n]*\)[^()\n]*)*\))\.to_u64\(\)', r'\1')
    s = re.sub(r'base\.fmt\(((?:[^()"]|\([^()]*\))*), "\.(\d)\?"\)', r'e2e.took_to(\1, \2)', s)
    # the first JSON value of a text (serde_json's streaming reader)
    s = re.sub(r'serde_json\.Deserializer\.from_str\((\w+)\)\.next\(\)\.and_then\(\{ r => r\.ok\(\) \}\)', r'e2e.first_json(\1)', s)
    s = calls(s, r'\banyhow\.Ok', lambda m, a: a[0])
    s = swap(s, r'\bdrop(?=\(\w+\))', 'e2e.dropped')
    return s


def main():
    for path in sys.argv[1:] or sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if path.endswith(('package.blood', '_embeds.blood')): continue
        s = open(path).read(); m = mend(s)
        if m != s: open(path, 'w').write(m)


if __name__ == '__main__': main()
