#!/usr/bin/env bash
# The figures that work/2026-12-18-service-architecture.md states about today's code, measured
# again: run from the root of the repository, `work/2026-12-18-service-architecture/measure.sh`.
# It reads the tree and writes nothing. Each figure is printed with the method it is measured by.
#
# Production code, everywhere below: the `.rs` files under a crate's `src/`, without:
# - the files of test modules: a file or directory named `tests`, `testing`, `tests.rs`,
#   `testing.rs` or `*_tests.rs`, and every module declared `#[cfg(test)] mod x;` (`x.rs`, `x/`);
# - every item gated by a `#[cfg(test)]` in column 0 - a `mod tests { … }` to its closing brace in
#   column 0, a `use`, an `impl`, a `fn` -, the attribute line included.
# Blank lines and comments count, as `wc -l` counts them. Files under a crate's `tests/` are left
# out. "All lines" counts every line of `src/`, tests included.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

python3 -I - <<'PY'
import os, re
from collections import Counter

KERNEL = "caelumora-kernel/src"
CYCLE = ["channel", "procedure", "view", "controller", "actor", "session", "command", "moderator"]


def test_files(src):
    """Every file of `src` that is test code by its name or by a `#[cfg(test)] mod x;`."""
    tests = set()
    for root, dirs, files in os.walk(src):
        for name in files:
            path = os.path.join(root, name)
            parts = os.path.relpath(path, src).split(os.sep)
            if any(p in ("tests", "testing") for p in parts[:-1]) or name in (
                "tests.rs", "testing.rs") or name.endswith("_tests.rs"):
                tests.add(path)
            if not name.endswith(".rs"):
                continue
            lines = open(path, encoding="utf-8").read().split("\n")
            base = root if name in ("mod.rs", "lib.rs", "main.rs") else path[:-3]
            for i, line in enumerate(lines[:-1]):
                m = re.match(r"(pub(\(crate\))? )?mod (\w+);", lines[i + 1])
                if line == "#[cfg(test)]" and m:
                    module = m.group(3)
                    tests.add(os.path.join(base, module + ".rs"))
                    for r, _, fs in os.walk(os.path.join(base, module)):
                        tests.update(os.path.join(r, f) for f in fs)
    return tests


def production(path):
    """The production lines of a file: without the items `#[cfg(test)]` gates."""
    kept, skip, block = [], False, False
    for line in open(path, encoding="utf-8").read().split("\n")[:-1]:
        if block:
            if line.startswith("}"):
                block = False
            continue
        if skip:
            if line.startswith("#["):
                continue
            skip = False
            if line.rstrip().endswith(";") and "{" not in line:
                continue
            block = not line.rstrip().endswith("}")
            continue
        if line == "#[cfg(test)]":
            skip = True
            continue
        kept.append(line)
    return kept


def rust_files(directory, src):
    tests = test_files(src)
    for root, _, files in os.walk(directory):
        for name in sorted(files):
            path = os.path.join(root, name)
            if name.endswith(".rs") and path not in tests:
                yield path


def lines_of(directory, src=KERNEL):
    return sum(len(production(p)) for p in rust_files(directory, src))


def all_lines_of(directory):
    return sum(
        len(open(os.path.join(r, f), encoding="utf-8").read().split("\n")) - 1
        for r, _, fs in os.walk(directory) for f in fs if f.endswith(".rs"))


def module_path(module):
    path = os.path.join(KERNEL, module)
    return path if os.path.isdir(path) else path + ".rs"


def lines_of_module(module):
    path = module_path(module)
    if os.path.isdir(path):
        own = path + ".rs"
        return lines_of(path) + (len(production(own)) if os.path.exists(own) else 0)
    return len(production(path))


def show(figure, value, method):
    print(f"{figure:<48} {value:>8}   {method}")


print("== The kernel (section 2)")
cycle = sum(lines_of_module(m) for m in CYCLE)
show("cycle modules, production lines", cycle, "+".join(CYCLE))
show("kernel, production lines", lines_of(KERNEL), KERNEL)
def all_lines_of_module(module):
    path = module_path(module)
    count = lambda p: len(open(p, encoding="utf-8").read().split("\n")) - 1
    if os.path.isdir(path):
        return all_lines_of(path) + (count(path + ".rs") if os.path.exists(path + ".rs") else 0)
    return count(path)


show("cycle modules, all lines of src/", sum(all_lines_of_module(m) for m in CYCLE),
     "tests included")
show("kernel, all lines of src/", all_lines_of(KERNEL), "tests included")

print("\n== The subjects' couplings (section 2): kernel modules named by `crate::<module>`")
# A module of the kernel named in production code, at the top of a `crate::` path or inside a
# `use crate::{…}` group; the subject itself left out, the generic machinery where it is a module
# of its own, and `error`, `registration` and `testing`, which serve every subject. Where the
# machinery lies in a module beside other code - `StoredDocument` and `Writing` in `controller`,
# the `EventBus` in `event`, `Backends` in `backend` - the module is counted, as the import does
# not say which part of it is used.
GENERIC = {"lifecycle", "compensation", "scoped", "behind", "error", "registration", "testing"}
MODULES = sorted(
    n[:-3] if n.endswith(".rs") else n for n in os.listdir(KERNEL) if n not in ("lib.rs",))


def named_by(path):
    text = "\n".join(production(path))
    names = set(re.findall(r"crate::(\w+)", text))
    for group in re.findall(r"use crate::\{([^;]*)\};", text, re.S):
        names.update(re.findall(r"(?:^|[,{\s])(\w+)(?=::|\s*[,}]|\s*$)", group))
    return {n for n in names if n in MODULES}


uses = {}
for module in MODULES:
    path = module_path(module)
    files = list(rust_files(path, KERNEL)) if os.path.isdir(path) else [path]
    if os.path.isdir(path) and os.path.exists(path + ".rs"):
        files.append(path + ".rs")
    uses[module] = set().union(*(named_by(f) for f in files)) - {module} if files else set()
for subject in ["user", "group", "project", "attachment", "workspace"]:
    own = sorted(uses[subject] - GENERIC)
    by = sorted(m for m, u in uses.items() if subject in u and m != subject and m not in GENERIC)
    print(f"{subject:<12} uses: {', '.join(own) or '-':<50} used by: {', '.join(by) or '-'}")
print(f"(left out on both sides: {', '.join(sorted(GENERIC))})")

print("\n== The procedures (sections 7, 8, 10 question 13)")
proc = os.path.join(KERNEL, "procedure")
left_out = {"executor.rs", "locks.rs", "testing.rs"}
show("procedures, production lines", sum(
    len(production(p)) for p in rust_files(proc, KERNEL)
    if os.path.basename(p) not in left_out), "procedure/ without executor, locks, testing")
show("procedure/session.rs, production lines", len(production(os.path.join(proc, "session.rs"))),
     "the procedures calling several services are a part: not measured mechanically")
show("template.rs, production lines", len(production(os.path.join(KERNEL, "template.rs"))), "")

print("\n== The frontends' uses past their row (section 7), production code")
for crate in ["caelumora-rest-server", "caelumora-tui"]:
    counts = Counter()
    for path in rust_files(f"{crate}/src", f"{crate}/src"):
        # A call chain may break after `kernel` or after `.`: join the lines first.
        text = re.sub(r"\s*\n\s*\.", ".", "\n".join(production(path)))
        called = r"\.(controller_manager|entity_stores|state_store|\w+_manager)\(\)"
        counts.update(re.findall(called, text))
    print(f"{crate:<24} " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))

print("\n== The crates, the views, the epic")
crates = [
    d for d in os.listdir(".") if d.startswith("caelumora-") and os.path.exists(f"{d}/Cargo.toml")]
show("crates of the workspace", len(crates), "caelumora-*/Cargo.toml")
views = open(os.path.join(KERNEL, "view/mod.rs"), encoding="utf-8").read()
fields = re.search(r"pub struct Views \{(.*?)\n\}", views, re.S).group(1)
names = [n for n in re.findall(r"^\s*(\w+):", fields, re.M)]
show("fields of `Views`", len(names), ", ".join(names))
status = Counter()
for name in os.listdir("issues"):
    if re.match(r"\d+-.*\.md$", name):
        text = open(os.path.join("issues", name), encoding="utf-8").read()
        if re.search(r"^\*\*Epic:\*\* \[632\]", text, re.M):
            status[re.search(r"^\*\*Status:\*\* (.*)$", text, re.M).group(1).strip()] += 1
show("issues of epic 632", sum(status.values()),
     ", ".join(f"{k} {v}" for k, v in sorted(status.items())))

print("\n== The sessions service (section 8)")
SESSIONS = ["session", "channel", "actor", "moderator", "command", "transport", "attachment"]
# What of its modules goes elsewhere: the person's actor to `caelumora-persons`, the leases of
# sessions to `caelumora-locks`.
ELSEWHERE = ["actor/user.rs", "actor/user", "session/leases.rs"]


def lines_elsewhere(count_file):
    total = 0
    for part in ELSEWHERE:
        path = os.path.join(KERNEL, part)
        files = [os.path.join(r, f) for r, _, fs in os.walk(path) for f in fs if f.endswith(".rs")]
        total += sum(count_file(f) for f in (files if os.path.isdir(path) else [path]))
    return total


whole = lambda p: len(open(p, encoding="utf-8").read().split("\n")) - 1
tests = test_files(KERNEL)
parts = sum(lines_of_module(m) for m in SESSIONS) - lines_elsewhere(
    lambda f: 0 if f in tests else len(production(f)))
every = sum(all_lines_of_module(m) for m in SESSIONS) - lines_elsewhere(whole)
show("its modules, production lines", parts,
     "+".join(SESSIONS) + ", without " + ", ".join(ELSEWHERE))
show("its modules, all lines of src/", every, "tests included")
# Its parts of the layers, chosen by file: what is of sessions, channels, threads and participants.
# `procedure/session.rs` is taken whole: the orchestrator's part of it, some 690 lines (section 8),
# is not taken off, as it is not told apart mechanically.
LAYERS = ["controller/" + f for f in ("channel", "channel_state", "session", "user_channel_state")]
LAYERS += ["view/" + f for f in ("channel", "participant", "session")]
LAYERS += ["procedure/" + f for f in (
    "channel", "follower", "holder", "in_session", "participant", "session", "thread")]
files = [os.path.join(KERNEL, f + ".rs") for f in LAYERS]
show("with its parts of the layers, production lines",
     parts + sum(len(production(f)) for f in files), ", ".join(LAYERS))
show("with its parts of the layers, all lines", every + sum(whole(f) for f in files),
     "tests included")
PY
