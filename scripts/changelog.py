#!/usr/bin/env python3
"""Maintain CHANGELOG.md from the titles of merged pull requests.

  changelog.py prepare <version>   add a section for <version> from the PRs merged since the last v* tag
  changelog.py notes <version>     print the section for <version> (release body); fails if it is missing
  changelog.py --self-test

PRs are squash-merged, so each one is a commit on main titled "<PR title> (#N)".
"""
import datetime
import pathlib
import re
import subprocess
import sys

PATH = pathlib.Path(__file__).resolve().parent.parent / "CHANGELOG.md"
UNRELEASED = "## [Unreleased]"
GROUPS = {"feat": "Features", "fix": "Fixes", "perf": "Performance"}
HIDDEN = {"chore", "ci", "build", "test", "docs", "style", "refactor"}


def git(*args):
    return subprocess.check_output(["git", *args], text=True, cwd=PATH.parent)


def render(subjects):
    sections = {}
    for subject in subjects:
        if not re.search(r"\(#\d+\)$", subject) or subject.startswith("Bump "):
            continue
        m = re.match(r"(\w+)(?:\([^)]*\))?!?:\s*(.+)", subject)
        kind, text = (m[1].lower(), m[2]) if m else ("", subject)
        if kind in HIDDEN:
            continue
        sections.setdefault(GROUPS.get(kind, "Other changes"), []).append(f"- {text}")
    order = [*GROUPS.values(), "Other changes"]
    return "\n\n".join(
        f"### {name}\n\n" + "\n".join(sections[name]) for name in order if name in sections
    )


def section(changelog, version):
    m = re.search(rf"^## \[{re.escape(version)}\][^\n]*\n(.*?)(?=^## \[|\Z)", changelog, re.M | re.S)
    return m[1].strip() if m else None


def prepare(version):
    changelog = PATH.read_text(encoding="utf8")
    if section(changelog, version) is not None:
        sys.exit(f"CHANGELOG.md already has a section for {version}")
    tags = git("tag", "--list", "v*", "--merged", "HEAD").split()
    if tags:
        last = git("describe", "--tags", "--abbrev=0", "--match", "v*").strip()
        body = render(git("log", "--first-parent", "--format=%s", f"{last}..HEAD").splitlines())
        body = body or "- Maintenance release."
    else:
        body = "First public release."
    date = datetime.date.today().isoformat()
    new = f"{UNRELEASED}\n\n## [{version}] - {date}\n\n{body}"
    PATH.write_text(changelog.replace(UNRELEASED, new, 1), encoding="utf8")
    print(f"Added {version} to CHANGELOG.md. Review and edit it before committing.")


def self_test():
    out = render([
        "feat(terminal): split panes (#4)", "fix: broken link (#5)", "Improve icons (#6)",
        "chore: tidy (#7)", "Bump serde from 1 to 2 (#8)", "direct commit",
    ])
    assert out == ("### Features\n\n- split panes (#4)\n\n### Fixes\n\n- broken link (#5)\n\n"
                   "### Other changes\n\n- Improve icons (#6)"), out
    doc = "## [Unreleased]\n\n## [1.2.0] - x\n\nnew\n\n## [1.1.0] - y\n\nold\n"
    assert section(doc, "1.2.0") == "new" and section(doc, "1.1.0") == "old"
    assert section(doc, "9.9.9") is None


match sys.argv[1:]:
    case ["prepare", version]:
        prepare(version)
    case ["notes", version]:
        body = section(PATH.read_text(encoding="utf8"), version)
        if not body:
            sys.exit(f"CHANGELOG.md has no section for {version}; run: scripts/changelog.py prepare {version}")
        print(body)
    case ["--self-test"]:
        self_test()
    case _:
        sys.exit(__doc__)
