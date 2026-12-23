"""Read two immutable Git trees. No checkout, compilation or application startup."""
import argparse
from collections import Counter
import io
import json
import math
from pathlib import Path
import re
import subprocess
import tarfile
import tomllib

from tree_sitter import Language, Parser
import tree_sitter_go
import tree_sitter_javascript
import tree_sitter_rust

RUST = "ac69095d4c5bd40a04795a037088007bf0e66cff"
GO = "4c12c1b5adb6e3d7cc19769a66f55782eddcc669"
PARSERS = {name: Parser(Language(module.language())) for name, module in (
    ("rust", tree_sitter_rust), ("go", tree_sitter_go), ("web", tree_sitter_javascript)
)}
FUNCTIONS = {
    "rust": {"function_item"},
    "go": {"function_declaration", "method_declaration"},
    "web": {"function_declaration", "method_definition", "arrow_function", "function_expression"},
}
# Count syntactic decision sites. Deliberately not a McCabe score.
BRANCHES = {
    "rust": {"if_expression", "for_expression", "while_expression", "loop_expression", "match_arm"},
    "go": {"if_statement", "for_statement", "expression_case", "type_case",
           "communication_case", "default_case"},
    "web": {"if_statement", "for_statement", "for_in_statement", "while_statement",
            "do_statement", "switch_case", "switch_default", "ternary_expression"},
}


def snapshot(repo, rev):
    def git(*args):
        return subprocess.check_output(["git", "-C", repo, *args])
    sha = git("rev-parse", "--verify", "--end-of-options", rev + "^{commit}").decode().strip()
    data = git("archive", "--format=tar", sha)
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        return sha, {f.name: archive.extractfile(f).read() for f in archive if f.isfile()}


def category(path):
    # Translation dictionaries are JS in Go's UI and YAML in Rust's.
    if path.startswith("app/frontend/src/lib/locales/"):
        return None
    if path.startswith("crates/") and path.endswith(".rs") and "/build.rs" not in path:
        return "rust", "/tests/" in path or path.endswith("/secrets_tests.rs")
    if path.startswith("app/") and path.endswith(".go"):
        return "go", path.endswith("_test.go") or "/internal/testenv/" in path
    if path.startswith(("app/frontend/src/", "app/frontend/tests/")) and path.endswith(
            (".js", ".css", ".svelte")):
        return "web", "/tests/" in path or "/test/" in path or path.endswith((".test.js", ".spec.js"))
    return None


def analyze(path, data, lang, test_file):
    lines = len(data.splitlines())
    if test_file:
        return 0, lines, []
    if path.endswith(".css"):
        return lines, 0, []
    # Keep offsets in the original .svelte file. Templates and CSS contribute
    # to file size only. There can be both module and instance scripts.
    parts = [(data, 0)]
    if path.endswith(".svelte"):
        parts = [(m[1], data.count(b"\n", 0, m.start(1)))
                 for m in re.finditer(rb"<script\b[^>]*>(.*?)</script>", data, re.S)]
        if not parts:
            raise ValueError(f"No script in {path}")
    tests, functions = set(), []

    def walk(node, offset):
        decisions = int(node.type in BRANCHES[lang])
        # Rust attributes are siblings of their target in Tree-sitter.
        skip = False
        for child in node.named_children:
            if lang == "rust" and child.type == "attribute_item":
                if re.sub(rb"\s+", b"", child.text) == b"#[cfg(test)]":
                    skip = True
            if skip:
                tests.update(range(child.start_point.row, child.end_point.row + 1))
                if child.type not in {"attribute_item", "line_comment", "block_comment"}:
                    skip = False
            else:
                decisions += walk(child, offset)
        if node.type not in FUNCTIONS[lang]:
            return decisions
        name = node.child_by_field_name("name")
        if not name and node.parent.type == "variable_declarator":
            name = node.parent.child_by_field_name("name")
        functions.append(dict(path=path, line=node.start_point.row + offset + 1,
                              name=name.text.decode() if name else "(anonymous)",
                              lines=node.end_point.row - node.start_point.row + 1,
                              decisions=decisions))
        return 0

    for source, offset in parts:
        # The Rust grammar reads "&raw[" as a raw pointer. Rename just this
        # identifier in memory, retaining all byte and line positions.
        if path == "crates/mimir-core/src/known_hosts.rs":
            source = source.replace(b"&raw[start..end]", b"&row[start..end]")
        root = PARSERS[lang].parse(source).root_node
        if root.has_error:
            raise ValueError(f"Parse error in {path}")
        walk(root, offset)
    return lines - len(tests), len(tests), functions


def distribution(values):
    ordered = sorted(values)
    return {f"p{p}": ordered[math.ceil(len(ordered) * p / 100) - 1] for p in (50, 95, 100)}


def summarize(files, lang):
    sizes, functions, counts = {}, [], Counter()
    for path, data in sorted(files.items()):
        group = category(path)
        if not group or group[0] != lang:
            continue
        app, tests, items = analyze(path, data, *group)
        counts["application_lines"] += app
        counts["test_lines"] += tests
        counts["test_only_files"] += int(group[1])
        if app:
            sizes[path] = app
            functions.extend(items)
    return dict(counts, application_files=len(sizes), file_lines=distribution(sizes.values()),
                files_over_1000=sum(size > 1000 for size in sizes.values()),
                largest_files=Counter(sizes).most_common(5), functions=len(functions),
                function_lines=distribution(f["lines"] for f in functions),
                decisions=distribution(f["decisions"] for f in functions),
                functions_over_100=sum(f["lines"] > 100 for f in functions),
                most_decisions=sorted(functions, key=lambda f: -f["decisions"])[:5],
                longest=sorted(functions, key=lambda f: -f["lines"])[:5])


def dependencies(rust, go):
    # Count declared direct names separately from resolved package entries.
    packages = tomllib.loads(rust["Cargo.lock"].decode())["package"]
    crates = [tomllib.loads(v.decode()) for k, v in rust.items()
              if k.startswith("crates/") and k.endswith("/Cargo.toml")]
    local = {c["package"]["name"] for c in crates}
    direct = {d for c in crates for d in c.get("dependencies", {})} - local
    modules = re.findall(rb"^\s*(\S+) v\S+([^\n]*)$", go["app/go.mod"], re.M)
    npm = json.loads(go["app/frontend/package.json"])
    lock = json.loads(go["app/frontend/package-lock.json"])["packages"]
    return {"rust": {"direct": len(direct), "locked_external": sum("source" in p for p in packages)},
            "go": {"direct": sum(b"// indirect" not in s for _, s in modules), "required": len(modules)},
            "web": {"direct": len(npm["dependencies"]), "dev": len(npm["devDependencies"]),
                    "lock_paths": len(lock) - 1}}


def actions(files):
    result = {}
    for path, data in files.items():
        if path.startswith(".github/workflows/") and path.endswith((".yml", ".yaml")):
            refs = re.findall(rb"\buses:\s*[^@\s]+@([^\s]+)", data)
            result[path] = {"uses": len(refs), "by_sha": sum(bool(re.fullmatch(
                rb"[0-9a-f]{40}", ref)) for ref in refs)}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("go_repo", type=Path)
    parser.add_argument("--rust-repo", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--rust-rev", default=RUST)
    parser.add_argument("--go-rev", default=GO)
    args = parser.parse_args()
    rs, rust = snapshot(args.rust_repo, args.rust_rev)
    gs, go = snapshot(args.go_repo, args.go_rev)
    result = {"commits": {"rust": rs, "go": gs}, "dependencies": dependencies(rust, go),
              "actions": {"rust": actions(rust), "go": actions(go)},
              "rust": summarize(rust, "rust"), "go": summarize(go, "go"), "web": summarize(go, "web")}
    print(json.dumps(result, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
