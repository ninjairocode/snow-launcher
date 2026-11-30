"""Reads `cargo tree -f '{p}|{l}'` output on stdin and prints, for the RPM
spec, the License expression (Snow's own licenses plus every crate linked
in) and one `Provides: bundled(crate(...))` line per crate. Used by
make-srpm.sh, so the spec follows Cargo.lock.

    python3 packaging/rpm/rpm_metadata.py license < tree.txt
    python3 packaging/rpm/rpm_metadata.py bundled < tree.txt
"""
import re
import sys

# Snow Launcher itself, and umu-launcher's umu-run built into it.
OWN = ["GPL-3.0-or-later", "GPL-3.0-only"]


def crates(lines):
    """(name, version, license) of each crate, Snow's own left out."""
    found = {}
    for line in lines:
        line = line.strip()
        if not line or "|" not in line:
            continue
        package, license_ = line.split("|", 1)
        # "name v1.2.3", maybe followed by " (path)"; cargo tree marks a
        # crate it already showed with " (*)", after the license.
        match = re.match(r"(\S+) v(\S+)", package)
        if not match or match.group(1).startswith("snowlauncher-"):
            continue
        license_ = re.sub(r"\s*\(\*\)$", "", license_.strip())
        found[(match.group(1), match.group(2))] = license_
    return [(name, version, lic) for (name, version), lic in sorted(found.items())]


def split_top(expression, word):
    """Splits on ` word ` outside parentheses."""
    parts, depth, start = [], 0, 0
    token = f" {word} "
    i = 0
    while i < len(expression):
        char = expression[i]
        if char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
        elif depth == 0 and expression.startswith(token, i):
            parts.append(expression[start:i])
            i += len(token)
            start = i
            continue
        i += 1
    parts.append(expression[start:])
    return [part.strip() for part in parts]


def unwrap(term):
    """`(A OR B)` without its outer parentheses, if they wrap it all."""
    while term.startswith("(") and term.endswith(")"):
        depth = 0
        for i, char in enumerate(term):
            depth += char == "("
            depth -= char == ")"
            if depth == 0 and i < len(term) - 1:
                return term
        term = term[1:-1].strip()
    return term


def terms(expression):
    """The AND terms of one SPDX expression, each written one way: the old
    "A/B" as "A OR B", and the choices of an OR in a fixed order (so "MIT OR
    Apache-2.0" and "Apache-2.0 OR MIT" count once)."""
    found = []
    for term in split_top(unwrap(expression.replace("/", " OR ")), "AND"):
        choices = split_top(unwrap(term), "OR")
        if len(choices) > 1:
            found.append("(" + " OR ".join(sorted(choices)) + ")")
        else:
            found.append(choices[0])
    return found


def license_expression(rows):
    licenses = {term for _, _, lic in rows if lic for term in terms(lic)}
    return " AND ".join(OWN + sorted(licenses - set(OWN)))


def main():
    rows = crates(sys.stdin)
    if not rows:
        sys.exit("rpm_metadata.py: no crates read on stdin")
    if sys.argv[1:] == ["license"]:
        print(license_expression(rows))
    elif sys.argv[1:] == ["bundled"]:
        for name, version, _ in rows:
            print(f"Provides:       bundled(crate({name})) = {version}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
