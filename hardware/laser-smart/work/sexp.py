"""Minimal S-expression reader/writer for KiCad files (.kicad_sym, .kicad_sch, .kicad_mod).

Why a home-made parser: the project must rebuild on any machine with Python and numpy only, and
KiCad's own Python API (pcbnew) does not expose the symbol library format.  KiCad files are plain S-expressions:
lists in parentheses, bare atoms (numbers, keywords) and double-quoted strings with backslash escapes.

Representation used everywhere in the project:
* a list node is a Python ``list`` whose first element is usually the keyword (``["pin", "passive", ...]``);
* a quoted string is a ``Str`` (subclass of ``str``) so the writer re-quotes it, a bare atom is a plain ``str``.
Keeping the distinction is what makes ``dump(parse(text))`` a faithful round trip (KiCad rejects ``(name R)`` where
it expects ``(name "R")``).
"""


class Str(str):
    """A string that was quoted in the source (and must be quoted again when written)."""


def parse(text):
    """Parse one S-expression (the first top-level list) and return it as nested lists.

    Parameters: text -- the file content.  Returns the root list.  Raises ValueError on unbalanced parentheses.
    """
    stack, cur, i, n = [], None, 0, len(text)
    root = None
    while i < n:
        c = text[i]
        if c == "(":
            new = []
            if cur is not None:
                cur.append(new)
                stack.append(cur)
            cur = new
            i += 1
        elif c == ")":
            if cur is None:
                raise ValueError("unbalanced ')' at %d" % i)
            if stack:
                cur = stack.pop()
            else:
                root = cur
                break
            i += 1
        elif c == '"':
            # Quoted string: KiCad escapes '"' and '\' with a backslash; newlines are written as "\n".
            j, buf = i + 1, []
            while text[j] != '"':
                if text[j] == "\\":
                    nxt = text[j + 1]
                    buf.append({"n": "\n", "t": "\t"}.get(nxt, nxt))
                    j += 2
                else:
                    buf.append(text[j])
                    j += 1
            cur.append(Str("".join(buf)))
            i = j + 1
        elif c.isspace():
            i += 1
        else:
            # Bare atom: everything up to the next delimiter.
            j = i
            while j < n and not text[j].isspace() and text[j] not in '()"':
                j += 1
            cur.append(text[i:j])
            i = j
    if root is None:
        raise ValueError("unbalanced '(': file truncated?")
    return root


def quote(s):
    """Return the KiCad quoted form of a Python string (escapes backslash, quote and newline)."""
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def dump(node, indent=0):
    """Serialise nested lists back to text.

    Short lists that contain no sub-list are written on one line, longer structures one child per line with tab
    indentation (the layout KiCad itself writes, so generated files diff cleanly against Eeschema-saved ones).
    """
    if not isinstance(node, list):
        return quote(node) if isinstance(node, Str) else str(node)
    if not any(isinstance(x, list) for x in node):
        return "(" + " ".join(dump(x) for x in node) + ")"
    pad = "\t" * (indent + 1)
    head = [dump(x) for x in node if not isinstance(x, list)]
    out = "(" + " ".join(head)
    for x in node:
        if isinstance(x, list):
            out += "\n" + pad + dump(x, indent + 1)
    return out + "\n" + "\t" * indent + ")"


def find(node, key):
    """First direct child list of `node` whose keyword is `key`, or None."""
    for x in node:
        if isinstance(x, list) and x and x[0] == key:
            return x
    return None


def find_all(node, key):
    """All direct child lists of `node` whose keyword is `key` (document order)."""
    return [x for x in node if isinstance(x, list) and x and x[0] == key]


def walk(node):
    """Yield every list node of the tree, depth first (the root included)."""
    yield node
    for x in node:
        if isinstance(x, list):
            yield from walk(x)
