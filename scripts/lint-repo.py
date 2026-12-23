#!/usr/bin/env python3
"""Repo hygiene guards that clippy cannot express (docs, ADRs, comments, structure).

Every rule exists because the problem happened once; add a rule when you fix a
new class of problem (see docs/lint-rules.md). Stdlib only. Exit 1 on violations.

    scripts/lint-repo.py            # all rules
    scripts/lint-repo.py --rule R3  # one rule
    scripts/lint-repo.py --self-test  # every pattern rule matches its bad samples
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {"target", "vendor", "reference", ".git", ".claude", "node_modules"}


def files(*suffixes):
    for p in ROOT.rglob("*"):
        if p.is_file() and p.suffix in suffixes and not (set(p.relative_to(ROOT).parts) & SKIP_DIRS):
            yield p


def rel(p):
    return str(p.relative_to(ROOT))


def rust_comment(line):
    """Comment text of a Rust line, or None. Ignores `//` inside string literals (approximate)."""
    s = line.lstrip()
    if s.startswith("//"):
        return s
    m = re.search(r'\s//\s.*$', line)
    if m and line[: m.start()].count('"') % 2 == 0:
        return m.group(0)
    return None


def production_code(text):
    """Source without `#[cfg(test)]` items; rustfmt puts their closing brace at the attribute's indent."""
    out, lines = [], iter(enumerate(text.splitlines(), 1))
    for n, line in lines:
        s = line.lstrip()
        if not s.startswith("#[cfg(test)]"):
            out.append((n, line))
            continue
        indent = line[: len(line) - len(s)]
        head = next((l.rstrip() for _, l in lines if not l.lstrip().startswith("#[")), "")
        if not head.endswith((";", ",", "}")):
            next((l for _, l in lines if l in (indent + "}", indent + "};")), None)
    return out


rules = {}


def rule(rid, why):
    def deco(fn):
        rules[rid] = (why, fn)
        return fn

    return deco


@rule("R1", "relative Markdown links must resolve")
def md_links():
    for f in files(".md"):
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            for m in re.finditer(r"\]\(([^)\s#]+)(?:#[^)]*)?\)", line):
                t = m.group(1)
                if t.startswith(("http:", "https:", "mailto:")):
                    continue
                if not (f.parent / t).resolve().exists():
                    yield f"{rel(f)}:{n}: dead link {t}"


@rule("R2", "`ADR NNNN` / adr/NNNN-* citations must name an existing ADR")
def adr_refs():
    have = {p.name[:4] for p in (ROOT / "docs/adr").glob("[0-9][0-9][0-9][0-9]-*.md")}
    for f in files(".md", ".rs", ".toml", ".sh", ".py"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            for m in re.finditer(r"ADRs? (\d{4}(?:(?:, |/|-| to )\d{4})*)|adr/(\d{4})-", line):
                for num in re.findall(r"\d{4}", m[1] or m[2]):
                    if num not in have:
                        yield f"{rel(f)}:{n}: ADR {num} does not exist"


@rule("R3", "ADRs: `# ADR NNNN:` title, Status exactly `Accepted`, no supersede/amend/update chatter")
def adr_shape():
    bad = re.compile(r"Superseded|Supersedes|Amended|Amends|\*\*Deciders|^> \*\*Update|Update \(\d", re.M)
    for f in sorted((ROOT / "docs/adr").glob("[0-9][0-9][0-9][0-9]-*.md")):
        t = f.read_text(encoding="utf8")
        if not t.startswith(f"# ADR {f.name[:4]}: "):
            yield f"{rel(f)}: first line must be `# ADR {f.name[:4]}: Title`"
        if not re.search(r"^## Status\n\nAccepted\n", t, re.M):
            yield f"{rel(f)}: `## Status` must be exactly `Accepted`"
        for m in bad.finditer(t):
            yield f"{rel(f)}: history chatter `{m.group(0)}`"


@rule("R4", "comments must not cite task ids, phases or deleted specs (history lives in git)")
def comment_task_ids():
    ids = r"\b[TR]\d{2}-\d{3}\b|\bR\d{2} F\d+\b"
    pat = re.compile(ids + r"|\bPhase \d+\b|\bWP\d+(\.\d+)?\b|[Ss]pec §|DESIGN\.md|Critical Rule|\(this task\)")
    for f in files(".rs"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            c = rust_comment(line)
            if c and pat.search(c):
                yield f"{rel(f)}:{n}: {c.strip()[:100]}"
    for f in files(".toml", ".json", ".sh", ".yml"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            if re.match(r"\s*(#|//)", line) and re.search(ids, line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R5", "no TODO/FIXME/XXX/HACK markers; fix it or write it in docs/tasks")
def todo_markers():
    pat = re.compile(r"\b(TODO|FIXME|XXX|HACK)\b")
    for f in files(".rs"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            c = rust_comment(line)
            if c and pat.search(c):
                yield f"{rel(f)}:{n}: {c.strip()[:100]}"


@rule("R6", "no legacy/deprecated/shim or history-narrating wording in comments; history belongs to git")
def compat_words():
    pat = re.compile(r"\b(legacy|back(ward)?s?[- ]compat\w*|deprecated|compat(ibility)? (type|view|re-export|adapter|snapshot|block|alias)\w*|shims?|formerly|this replaced|instead of the old|old version|used to (be|have|hold|do|live|own)|previously (was|held|had|did|lived|owned)|no longer (holds|owns|observes|uses))\b", re.I)
    for f in files(".rs"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            c = rust_comment(line)
            if c and pat.search(c):
                yield f"{rel(f)}:{n}: {c.strip()[:100]}"


@rule("R26", "release workflow: `scripts/check.sh` gates the bundle in job `build` and only the `release` job can read the updater key")
def release_gate():
    path = ROOT / ".github/workflows/release.yml"
    text = path.read_text(encoding="utf8")
    jobs = re.split(r"^  ([a-z_]+):\n", text.split("\njobs:\n", 1)[1], flags=re.M)
    body = dict(zip(jobs[1::2], jobs[2::2]))
    build = body.get("build", "")
    gate, package = build.find("scripts/check.sh"), build.find("scripts/package-macos.sh")
    if gate < 0 or (package >= 0 and gate > package):
        yield f"{rel(path)}: job `build` must run scripts/check.sh before packaging"
    for name, job in body.items():
        if name != "release" and "secrets.LABONAIR_UPDATER" in job:
            yield f"{rel(path)}: job `{name}` reads the updater key; only `release` may"


@rule("R25", "a `.focus(..)`/`.active(..)` style must not set text properties: GPUI then drops the element's font size")
def focus_text_style():
    setters = re.compile(r"\.(text_[a-z0-9_]+|font(_[a-z]+)?|italic|underline|line_through|line_height|whitespace_[a-z]+)\(")
    for f in files(".rs"):
        text = f.read_text(encoding="utf8", errors="ignore")
        for m in re.finditer(r"\.(focus|in_focus|active|group_active)\(", text):
            depth, end = 1, m.end()
            while depth and end < len(text):
                depth += {"(": 1, ")": -1}.get(text[end], 0)
                end += 1
            if setters.search(text, m.end(), end):
                yield f"{rel(f)}:{text.count(chr(10), 0, m.start()) + 1}: text style inside `.{m.group(1)}(..)`"


@rule("R7", "every crate root needs a `//!` module doc")
def crate_docs():
    for f in sorted(ROOT.glob("crates/*/src/lib.rs")) + sorted(ROOT.glob("crates/*/src/main.rs")):
        if not any(l.startswith("//!") for l in f.read_text(encoding="utf8").splitlines()[:8]):
            yield f"{rel(f)}: missing `//!` crate doc"


@rule("R8", "backticked repo paths in docs must exist (`crates/…`, `scripts/…`, `docs/…`)")
def doc_paths():
    pat = re.compile(r"`((?:crates|scripts|docs)/[A-Za-z0-9_./-]+?)(?::\d+(?:-\d+)?)?`")
    for f in files(".md"):
        if rel(f).startswith(("docs/ideas/", "docs/tasks/")):  # plans may name paths that do not exist yet
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            for m in pat.finditer(line):
                p = m.group(1).rstrip("/.")
                if "*" in p or "<" in p:
                    continue
                if not (ROOT / p).exists():
                    yield f"{rel(f)}:{n}: missing path {p}"


@rule("R9", "every docs/*.md must be indexed in docs/README.md")
def doc_index():
    idx = (ROOT / "docs/README.md").read_text(encoding="utf8")
    for f in sorted((ROOT / "docs").glob("*.md")):
        if f.name != "README.md" and f.name not in idx:
            yield f"{rel(f)}: not linked from docs/README.md"


@rule("R10", "no stray build/OS artifacts tracked by git")
def stray():
    out = subprocess.run(["git", "ls-files"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    for name in out.splitlines():
        if re.search(r"(^|/)(\.DS_Store|__pycache__/)|\.(pyc|orig|rej)$", name):
            yield f"{name}: stray artifact"


@rule("R11", "only `labonair-settings-json` names config.json; use `config_file::CONFIG_FILE` and its writer")
def config_literal():
    for f in files(".rs"):
        if rel(f).startswith("crates/settings-json/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if '"config.json"' in line:
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"


@rule("R12", "no hand-rolled temp-then-rename writes; use `labonair_util::fs::atomic_write`")
def fixed_tmp():
    pat = re.compile(r'with_extension\("[a-z.]*tmp"\)')
    for f in files(".rs"):
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if pat.search(line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"


@rule("R13", "only `labonair-git-transport` runs git; consume `labonair_git::GitService`")
def git_process():
    for f in files(".rs"):
        if rel(f).startswith("crates/git-transport/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if 'Command::new("git")' in line:
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"


@rule("R14", "setting accessors take defaults from `<Area>Content::defaults()`, never a literal fallback")
def setting_default_literals():
    f = ROOT / "crates/settings/src/concrete.rs"
    for n, line in production_code(f.read_text(encoding="utf8")):
        if re.search(r"\b(unwrap_or|unwrap_or_else|map_or)\(", line):
            yield f"{rel(f)}:{n}: {line.strip()[:100]}"


@rule("R15", "no global service locators; inject services from the composition root")
def service_locator():
    pat = re.compile(r"^\s*(pub(\(\w+\))? )?static \w+: (std::sync::)?(Mutex|RwLock|OnceLock|LazyLock)<.*(dyn |Services|Context>)")
    for f in files(".rs"):
        if rel(f).startswith("vendor/") or rel(f).startswith("reference/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if pat.search(line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"


@rule("R16", "temp paths take uniqueness from a Uuid; the clock repeats between parallel tests")
def clock_temp_names():
    for f in files(".rs"):
        t = f.read_text(encoding="utf8")
        if "temp_dir()" in t and "as_nanos()" in t:
            yield f"{rel(f)}: builds temp paths and reads `as_nanos()`; use `uuid::Uuid::new_v4()`"

@rule("R17", "comments describe this app, not the predecessor it was ported from")
def predecessor_narration():
    pat = re.compile(r"reference-src|\.tsx\b|\bTauri\b|\bZustand\b|\bfrontend\b|\b[Pp]orts? (of|from)\b|\bPorted\b|[Rr]eference (app|web|default|behaviour)|[Tt]he reference\b(?! lookup)")
    for f in files(".rs"):
        for n, line in enumerate(f.read_text(encoding="utf8", errors="ignore").splitlines(), 1):
            c = rust_comment(line)
            if c and pat.search(c):
                yield f"{rel(f)}:{n}: {c.strip()[:100]}"

@rule("R18", "byte sizes are formatted by `labonair_util::size::format_bytes` only")
def byte_formatters():
    for f in files(".rs"):
        if rel(f).startswith("crates/util/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if re.search(r"\bfn format_bytes\b", line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R20", "Only a binary's main may end the process; anything else quits through the app")
def process_exit():
    for f in files(".rs"):
        if f.name == "main.rs":
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if re.search(r"\bprocess::(exit|abort)\b", line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R21", "Relative times are formatted by labonair_util::time::ago")
def ago_formatters():
    for f in files(".rs"):
        if rel(f).startswith("crates/util/"):
            continue
        for n, line in production_code(f.read_text(encoding="utf8")):
            if re.search(r'"[^"]*\{[^"]*\bago"', line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R27", "civil dates are computed by `labonair_util::time` only")
def civil_dates():
    for f in files(".rs"):
        if rel(f).startswith("crates/util/"):
            continue
        for n, line in production_code(f.read_text(encoding="utf8")):
            if "719_468" in line:
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R28", "shell quoting lives in `labonair_util::shell` only")
def shell_quoters():
    for f in files(".rs"):
        if rel(f).startswith("crates/util/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if re.search(r"\bfn shell_quote\b", line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R29", "`crates/settings` holds values only: command registration belongs to the feature owners, so it never references `labonair-commands`")
def settings_registers_no_commands():
    for f in files(".rs", ".toml"):
        if not rel(f).startswith("crates/settings/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if re.search(r"labonair[-_]commands", line):
                yield f"{rel(f)}:{n}: {line.strip()[:100]}"

@rule("R23", "destructive confirmations use `labonair_ui_kit::confirm_dialog`, not hand-built dialogs")
def confirm_dialogs():
    surface = re.compile(r"\b(modal_overlay|modal_overlay_with_exit|dialog_surface)\(")
    for f in files(".rs"):
        if rel(f).startswith("crates/ui-kit/"):
            continue
        lines = f.read_text(encoding="utf8").splitlines()
        for n, line in enumerate(lines):
            if "ButtonVariant::TintedError" in line and any(surface.search(l) for l in lines[max(0, n - 60) : n]):
                yield f"{rel(f)}:{n + 1}: destructive button in a hand-built dialog; use `confirm_dialog`"

API_WIRE_FILES = (
    "crates/terminal-host/src/protocol.rs",
    "crates/terminal-core/src/resume_protocol.rs",
    "crates/layout/src/tree_intent.rs",
    "crates/workspace-storage/src/lib.rs",
    "crates/workspace-storage/src/move_tab.rs",
    "crates/ssh/src/lib.rs",
    "crates/transfers/src/lib.rs",
)
API_LOCK = "crates/terminal-host/api-revision.lock"


def api_wire_state():
    """`(API_REVISION, hash of the wire files' production code without comments)`."""
    import hashlib

    digest = hashlib.sha256()
    for name in API_WIRE_FILES:
        text = (ROOT / name).read_text(encoding="utf8")
        for _, line in production_code(text):
            if rust_comment(line) is None and line.strip():
                digest.update(line.strip().encode("utf8") + b"\n")
    protocol = (ROOT / API_WIRE_FILES[0]).read_text(encoding="utf8")
    revision = re.search(r"API_REVISION: u32 = (\d+);", protocol)
    return (revision.group(1) if revision else "?"), digest.hexdigest()[:16]


@rule("R24", "wire types change only together with a reviewed `API_REVISION` (`--update-api-lock` records the review)")
def api_revision_lock():
    revision, digest = api_wire_state()
    lock = ROOT / API_LOCK
    locked = lock.read_text(encoding="utf8").split() if lock.exists() else []
    if locked != [revision, digest]:
        yield (
            f"{API_LOCK}: locked {' '.join(locked) or 'nothing'}, now {revision} {digest}. "
            "A change of a message, a wire type or its meaning raises `API_REVISION`; then run "
            "`python3 -I scripts/lint-repo.py --update-api-lock`"
        )


SIZE_LIMIT = 2000
# Files already over the limit may not grow; lower an entry when its file shrinks.
SIZE_BASELINE = {
    "crates/workspace/src/workspace.rs": 6815,
    "crates/panel-scm/src/panel_scm.rs": 5031,
    "crates/panel-explorer/src/panel_explorer.rs": 4068,
    "crates/sftp-ui/src/view.rs": 3773,
    "crates/hosts-ui/src/hosts.rs": 3566,
    "crates/editor-ui/src/editor/language_services.rs": 3174,
    "crates/editor/src/lsp_process.rs": 2401,
    "crates/editor/src/editing.rs": 2929,
    "crates/panel-snippets/src/panel_snippets.rs": 2817,
    "crates/panel-scm/src/project_diff.rs": 2798,
    "crates/settings-ui/src/schema.rs": 2765,
    "crates/editor-ui/src/preview.rs": 2769,
    "crates/git-transport/src/mod.rs": 2732,
    "crates/editor-ui/src/editor.rs": 2701,
    "crates/hosts-ui/src/hosts/page.rs": 2600,
    "crates/terminal-host/src/server.rs": 2533,
    "crates/scripting/src/lib.rs": 2506,
    "crates/workspace/src/shared_workspace.rs": 2296,
    "crates/editor/src/language_services.rs": 2225,
    "crates/settings-ui/src/view.rs": 2206,
    "crates/editor/src/vim.rs": 2174,
    "crates/settings-ui/src/panes/generic.rs": 2129,
    "crates/ssh-transport/src/forwards.rs": 2142,
    "crates/panel-git-graph/src/panel_git_graph.rs": 2088,
    "crates/terminal-host/src/protocol.rs": 2006,
}


@rule("R19", f"Rust files stay under {SIZE_LIMIT} lines; larger ones only shrink")
def file_size():
    for f in files(".rs"):
        n = len(f.read_text(encoding="utf8").splitlines())
        allowed = SIZE_BASELINE.get(rel(f), SIZE_LIMIT)
        if n > allowed:
            yield f"{rel(f)}: {n} lines, allowed {allowed}; move code into a module"

APP_SRC_LINES = 1209


@rule("R30", f"`crates/app/src` is a composition root: at most {APP_SRC_LINES} lines in total, only shrinking")
def app_stays_thin():
    total = sum(len(f.read_text(encoding="utf8").splitlines()) for f in files(".rs") if rel(f).startswith("crates/app/src/"))
    if total > APP_SRC_LINES:
        yield f"crates/app/src: {total} lines, allowed {APP_SRC_LINES}; move feature logic into its owning crate"


SETTINGS_REF = "labonair_" + "settings::"
# References to the settings crate per crate; lower an entry when a crate sheds references.
SETTINGS_REF_BASELINE = {
    "background": 5,
    "command-palette": 2,
    "editor-ui": 19,
    "hosts-ui": 3,
    "keymap-ui": 5,
    "notifications": 2,
    "onboarding": 8,
    "panel-explorer": 4,
    "panel-scm": 8,
    "settings": 8,
    "settings-macros": 6,
    "settings-ui": 28,
    "sftp-ui": 5,
    "shell": 25,
    "terminal": 2,
    "theme-ui": 21,
    "workspace": 63,
}


@rule("R31", "crates reference `labonair_settings::` no more often than their baseline; crates absent from it have none")
def settings_refs():
    counts = {}
    for f in files(".rs"):
        parts = rel(f).split("/")
        if parts[0] == "crates" and len(parts) > 2:
            counts[parts[1]] = counts.get(parts[1], 0) + f.read_text(encoding="utf8").count(SETTINGS_REF)
    for crate, n in sorted(counts.items()):
        allowed = SETTINGS_REF_BASELINE.get(crate, 0)
        if n > allowed:
            yield f"crates/{crate}: {n} `{SETTINGS_REF}` references, allowed {allowed}; read settings through the owner's contract"


@rule("R32", "feature crates take colors from the ui-kit `Palette`, not a local `struct Colors` copy of its fields")
def local_color_structs():
    local = re.compile(r"^\s*(pub(\([a-z]+\))?\s+)?struct Colors\b")
    for f in files(".rs"):
        path = rel(f)
        if not path.startswith("crates/") or path.startswith("crates/ui-kit/"):
            continue
        for n, line in enumerate(f.read_text(encoding="utf8").splitlines(), 1):
            if local.match(line):
                yield f"{path}:{n}: local `struct Colors`; read the ui-kit `Palette` and derive extra tokens from it"


def samples():
    """`{rule: [(path, text)]}`; each entry alone must be reported. Joined strings
    keep the samples themselves from tripping the guards on this file."""
    rs = "crates/x/src/a.rs"
    adr = "docs/adr/0001-x.md"
    good_adr = "# ADR 0001: X\n\n## Status\n\nAccepted\n"

    def comments(*words):
        return [(rs, f"// {w}\n") for w in words]

    def code(*lines):
        return [(rs, line + "\n") for line in lines]

    return {
        "R1": [("a.md", "[x]" + "(missing.md)\n")],
        "R2": [("a.md", "ADR" + " 9999\n"), ("a.md", "adr" + "/9999-x\n")],
        "R3": [(adr, "# X\n"), (adr, "# ADR 0001: X\n")]
        + [(adr, good_adr + w + "\n") for w in ("Superseded", "Supersedes", "Amended", "Amends", "**Deciders", "> **Update", "Update (2")],
        "R4": comments("T20" + "-007", "R12" + " F3", "Phase" + " 4", "WP" + "1.2", "spec" + " §", "DESIGN" + ".md", "Critical" + " Rule", "(this" + " task)")
        + [("a.toml", "# T20" + "-007\n")],
        "R5": comments("TO" + "DO", "FIX" + "ME", "X" + "XX", "HA" + "CK"),
        "R6": comments("legacy", "backward compatible", "backwards-compat", "deprecated", "compat type", "compatibility aliases", "shim", "shims", "formerly", "this replaced", "instead of the old", "old version", "used to be", "previously held", "no longer owns"),
        "R26": [
            (".github/workflows/release.yml", "\njobs:\n  build:\n    run: scripts/package-macos.sh\n"),
            (".github/workflows/release.yml", "\njobs:\n  build:\n    run: scripts/check.sh\n    key: ${{ secrets.LABONAIR_UPDATER_PRIVATE_KEY }}\n"),
        ],
        "R25": code(".focus(move |s| s.bg(c)" + ".text_color(c))", ".focus(|s| s" + ".font_weight(w))", ".active(|s| s" + ".underline())"),
        "R8": [("a.md", "`crates/" + "missing.rs`\n")],
        "R10": [("a.orig", "x\n")],
        "R11": code('let p = "config' + '.json";'),
        "R12": code('p.with_extension("json.tmp")'),
        "R13": code('Command::new("git")'),
        "R14": [("crates/settings/src/concrete.rs", "x.unwrap_or(1)\n")],
        "R15": code("static S: OnceLock<Arc<dyn T>> = x;", "pub(crate) static S: std::sync::Mutex<AppContext> = x;"),
        "R16": code("temp_dir(); as_nanos()"),
        "R17": comments("reference" + "-src", "view.tsx", "Tauri", "Zustand", "frontend", "port of x", "Ported", "reference app", "the reference"),
        "R18": code("fn format_bytes(n: u64) {}"),
        "R20": code("std::process::exit(1);", "process::abort();"),
        "R21": code('format!("{n}m ago")'),
        "R27": code("let z = days + 719" + "_468;"),
        "R28": code("pub fn shell_" + "quote(s: &str) -> String {"),
        "R29": [
            ("crates/settings/src/a.rs", "use labonair_" + "commands::Commands;\n"),
            ("crates/settings/Cargo.toml", "labonair-" + 'commands-core = { path = "../commands-core" }\n'),
        ],
        "R30": [("crates/app/src/main.rs", "x\n" * (APP_SRC_LINES + 1))],
        "R31": [("crates/x/src/a.rs", SETTINGS_REF + "get();\n")],
        "R32": code("struct Colors {", "pub(crate) struct Colors {"),
        "R23": [("crates/x/src/a.rs", "modal_overlay(\"d\");\nButtonVariant::TintedError\n")],
    }


# Rules that compare files or count lines instead of matching a pattern.
NO_SAMPLE = {"R7", "R9", "R19", "R24"}


def self_test():
    global ROOT
    cases = samples()
    failed = [f"{rid}: no samples" for rid in rules if rid not in cases and rid not in NO_SAMPLE]
    real_root = ROOT
    for rid, entries in cases.items():
        for path, text in entries:
            with tempfile.TemporaryDirectory() as tmp:
                ROOT = Path(tmp).resolve()
                (ROOT / path).parent.mkdir(parents=True, exist_ok=True)
                (ROOT / path).write_text(text, encoding="utf8")
                if rid == "R10":
                    subprocess.run(["git", "init", "-q"], cwd=ROOT, check=True)
                    subprocess.run(["git", "add", "-f", path], cwd=ROOT, check=True)
                if not list(rules[rid][1]()):
                    failed.append(f"{rid}: sample not reported: {text.strip()!r}")
    ROOT = real_root
    for line in failed:
        print("  " + line)
    print(f"lint-repo self-test: {len(failed)} failure(s)" if failed else "lint-repo self-test: ok")
    return 1 if failed else 0


def main(argv):
    if "--self-test" in argv:
        return self_test()
    if "--update-api-lock" in argv:
        revision, digest = api_wire_state()
        lock = ROOT / API_LOCK
        locked = lock.read_text(encoding="utf8").split() if lock.exists() else []
        if locked and locked[0] == revision and locked[1] != digest and "--no-wire-change" not in argv:
            print(
                f"API_REVISION is still {revision} but the wire sources changed: raise it, or pass "
                "--no-wire-change after checking that no message, wire type or meaning changed"
            )
            return 1
        (ROOT / API_LOCK).write_text(f"{revision} {digest}\n", encoding="utf8")
        print(f"{API_LOCK}: {revision} {digest}")
        return 0
    only = argv[argv.index("--rule") + 1] if "--rule" in argv else None
    failed = 0
    for rid, (why, fn) in rules.items():
        if only and rid != only:
            continue
        hits = list(fn())
        if hits:
            failed += len(hits)
            print(f"\n[{rid}] {why}: {len(hits)}")
            for h in hits[:200]:
                print("  " + h)
            if len(hits) > 200:
                print(f"  … {len(hits) - 200} more")
    print(f"\nlint-repo: {failed} violation(s)" if failed else "lint-repo: ok")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
