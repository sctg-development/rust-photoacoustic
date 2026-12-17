"""Minimal S-expression reader/writer for KiCad files.

KiCad files are nested lists of atoms; strings are double-quoted with backslash escapes.
Parsed form: list for "( ... )", str for atoms. Quoted strings are wrapped in `Q` so the
writer can re-quote them exactly.
"""


class Q(str):
    """A quoted string atom."""


def parse(text):
    tokens = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c in ' \t\r\n':
            i += 1
        elif c in '()':
            tokens.append(c)
            i += 1
        elif c == '"':
            j = i + 1
            buf = []
            while text[j] != '"':
                if text[j] == '\\':
                    j += 1
                    buf.append({'n': '\n', 't': '\t'}.get(text[j], text[j]))
                else:
                    buf.append(text[j])
                j += 1
            tokens.append(Q(''.join(buf)))
            i = j + 1
        else:
            j = i
            while j < n and text[j] not in ' \t\r\n()"':
                j += 1
            tokens.append(text[i:j])
            i = j
    stack = [[]]
    for t in tokens:
        if t == '(' and not isinstance(t, Q):
            stack.append([])
        elif t == ')' and not isinstance(t, Q):
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(t)
    return stack[0][0]


def quote(s):
    return '"' + str(s).replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n') + '"'


def dump(node, indent=0):
    """Serialise a parsed tree (lists, str, Q, numbers)."""
    if not isinstance(node, list):
        if isinstance(node, Q):
            return quote(node)
        if isinstance(node, float):
            s = f"{node:.4f}".rstrip('0').rstrip('.')
            return '0' if s == '-0' else s
        return str(node)
    simple = all(not isinstance(x, list) for x in node)
    if simple:
        return '(' + ' '.join(dump(x) for x in node) + ')'
    pad = '  ' * (indent + 1)
    parts = []
    head = []
    for x in node:
        if isinstance(x, list):
            break
        head.append(dump(x))
    rest = node[len(head):]
    out = '(' + ' '.join(head)
    for x in rest:
        out += '\n' + pad + dump(x, indent + 1)
    return out + ')'


def find(node, key):
    """All direct children lists whose head is `key`."""
    return [x for x in node if isinstance(x, list) and x and x[0] == key]


def first(node, key):
    r = find(node, key)
    return r[0] if r else None
