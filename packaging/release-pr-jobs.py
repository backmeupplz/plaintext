#!/usr/bin/env python3
"""Which of release.yml's jobs a pull request runs: the ones that check what it changes since BASE (its merge base).
Prints GITHUB_OUTPUT lines: targets=<JSON matrix of the build job's legs>, cli=<the targets the desktop job builds for
the groups' checks, space-separated> and <group>=true|false for each group below.
Releases and pushes to main don't use this: they run every job.
  python3 packaging/release-pr-jobs.py BASE          (in a checkout of the pull request, with BASE fetched)
  python3 packaging/release-pr-jobs.py --self-test
"""
import itertools
import json
import re
import subprocess
import sys

# the build job's legs, as release.yml's matrix lists them for releases
LEGS = {
    "aarch64-apple-darwin": {"os": "macos-latest", "target": "aarch64-apple-darwin", "server": True},
    "x86_64-apple-darwin": {"os": "macos-latest", "target": "x86_64-apple-darwin", "server": True},
    "x86_64-unknown-linux-musl": {"os": "ubuntu-24.04", "target": "x86_64-unknown-linux-musl", "server": True},
    "aarch64-unknown-linux-musl": {"os": "ubuntu-24.04", "target": "aarch64-unknown-linux-musl", "server": True},
    "x86_64-pc-windows-gnu": {"os": "ubuntu-24.04", "target": "x86_64-pc-windows-gnu", "server": False},
}
ALL = set(LEGS)
LINUX = {"x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"}
# group: (the jobs it checks, the other groups and the command line's builds those take). A pull request uploads
# nothing: the desktop job runs each group's checks itself (ppa's in ppa-check) and builds what they take (cli),
# never the Mac builds.
GROUPS = {
    "desktop": ({"desktop"}, set(), set()),
    "packages": ({"packages", "packages-check"}, {"desktop"}, LINUX),
    "appimage": ({"appimage-check"}, {"desktop"}, set()),
    "snap": ({"snap"}, {"desktop"}, {"x86_64-unknown-linux-musl"}),
    "ppa": ({"ppa", "ppa-check"}, set(), set()),
    "mcpb": ({"mcpb", "desktop"}, set(), LINUX | {"x86_64-pc-windows-gnu"}),  # the desktop job checks it on pull requests
    "extension": ({"extension"}, set(), set()),
    "chocolatey": ({"chocolatey-pack"}, set(), set()),
    "mac": ({"mac-app"}, set(), set()),  # backmeupplz's pull requests only (it signs and notarizes)
}
EVERYTHING = "*"
# path patterns (re.fullmatch) and what they need: groups, build legs ("build:all"), EVERYTHING, or nothing
PATHS = [
    (r"packaging/rustup-init\.sh", {"build:all", "desktop", "ppa", "extension", "mac"}),
    (r"packaging/check-build-dir\.sh", {"build:all", "mac"}),
    (r"apple/(release\.sh|direct/.*)", {"mac"}),
    (r"packaging/(libudev-pkg-config|release-tools|release-build)\.sh", {"build:all"}),
    (r"packaging/(linux-packages\.sh|check-packages\.sh|nfpm/.*)", {"packages"}),
    (r"packaging/release-pr-cli\.sh", {"packages", "snap", "mcpb"}),  # the desktop job's builds for these
    (r"linux/packaging/check-appimage\.sh", {"appimage"}),
    (r"packaging/snap/.*", {"snap"}),
    (r"packaging/ppa/.*", {"ppa"}),
    (r"packaging/mcp/.*", {"mcpb"}),
    # windows-packages.sh checks the release's SHA256SUMS with verify.sh, which takes the key from docs/install
    (r"docs/install|packaging/(windows-packages\.sh|verify\.sh|chocolatey/.*|scoop/.*|winget/.*)", {"chocolatey"}),
    # the AUR packages are test-builds.yml's, the Flatpak isn't built in CI
    (r"linux/packaging/(aur/.*|aur-cli/.*|aur-push\.sh|check-aur\.sh|flatpak/.*|screenshots/.*)", set()),
    # smoke.sh starts the app in packages-check, appimage-check and ppa-check; the PPA installs the desktop file, icons
    # and metainfo from here too
    (r"linux/packaging/.*", {"desktop", "packages", "appimage", "snap", "ppa"}),
    # only release-only jobs use these, so a pull request checks nothing of them
    (r"packaging/(README\.md|upstream\.md|image\.sh|selfhost\.sh|forgejo-packages\.sh)", set()),
    (r"packaging/(alpine|apps-repo|casaos|cloudron|fedora|homebrew|nixpkgs|npm|truenas|umbrel|unraid|yunohost)/.*", set()),
    (r"packaging/release-pr-jobs\.py", {EVERYTHING}),
    (r"\.forgejo/workflows/release\.yml", set()),  # job by job, below
    (r"\.forgejo/workflows/test-builds\.yml", set()),  # for the self-test, which checks its uploads
    (r"packaging/.*", {EVERYTHING}),  # anything new under packaging/ runs it all until it has a line above
]


def jobs_of(text):
    """release.yml's top level without comments, and each job's lines without comments, and each job's needs."""
    top, blocks, job = [], {}, None
    after_jobs = False
    for line in text.splitlines():
        if not line.strip() or (line.strip().startswith("#") and not line.strip().startswith("#!")):
            continue
        if line == "jobs:":
            after_jobs = True
            continue
        m = re.fullmatch(r"  ([A-Za-z0-9_-]+):\s*(#.*)?", line) if after_jobs else None
        if m:
            job = m.group(1)
            blocks[job] = []
        elif after_jobs and job:
            blocks[job].append(line)
        else:
            top.append(line)
    needs = {}
    for name, lines in blocks.items():
        needs[name] = set()
        listed = False  # needs: as a list on the lines below
        for line in lines:
            m = re.fullmatch(r"    needs: *\[?([^\]#]*)\]?.*", line)
            if m:
                needs[name] = {n.strip() for n in m.group(1).split(",") if n.strip()}
                listed = not needs[name]
            elif listed and (m := re.fullmatch(r"      - *([A-Za-z0-9_-]+).*", line)):
                needs[name].add(m.group(1))
            else:
                listed = False
    return top, blocks, needs


def select(files, old_yml, new_yml):
    want = set()
    for f in files:
        for pattern, groups in PATHS:
            if re.fullmatch(pattern, f):
                want |= groups
                break
    if ".forgejo/workflows/release.yml" in files:
        old_top, old_blocks, _ = jobs_of(old_yml)
        new_top, new_blocks, needs = jobs_of(new_yml)
        if old_top != new_top:
            want.add(EVERYTHING)  # on, env, concurrency: every job sees them
        changed = {j for j in set(old_blocks) | set(new_blocks) if old_blocks.get(j) != new_blocks.get(j)}
        # and the jobs that use a changed job's output, which may have changed with it
        grew = True
        while grew:
            more = {j for j, n in needs.items() if n & changed} - changed
            changed |= more
            grew = bool(more)
        if "build" in changed:
            want.add("build:all")
        for group, (jobs, _, _) in GROUPS.items():
            if jobs & changed:
                want.add(group)
    if EVERYTHING in want:
        want = set(GROUPS) | {"build:all"}
    cli = set()  # the builds the wanted groups take, which the desktop job makes for them
    grew = True
    while grew:  # what the wanted groups need
        more = set()
        for group in want & set(GROUPS):
            more |= GROUPS[group][1]
            cli |= GROUPS[group][2]
        grew = bool(more - want)
        want |= more
    # the build job only for what changes it: the desktop job's own builds don't check its YAML
    legs = [LEGS[t] for t in LEGS if "build:all" in want]
    return {g: g in want for g in GROUPS}, legs, [t for t in LEGS if t in cli]


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    base = sys.argv[1]
    git = lambda *a: subprocess.run(["git", *a], check=True, capture_output=True, text=True).stdout
    files = git("diff", "-z", "--name-only", "--no-renames", base, "HEAD").split("\0")[:-1]
    old = git("show", f"{base}:.forgejo/workflows/release.yml")
    new = open(".forgejo/workflows/release.yml").read()
    groups, legs, cli = select(files, old, new)
    print(f"targets={json.dumps(legs, separators=(',', ':'))}")
    print(f"cli={' '.join(cli)}")
    for g, on in groups.items():
        print(f"{g}={'true' if on else 'false'}")
    print("\n".join(files), file=sys.stderr)


def split(expr, op):
    """EXPR's operands of OP outside parentheses."""
    parts, depth, start = [], 0, 0
    for i, ch in enumerate(expr):
        depth += (ch == "(") - (ch == ")")
        if depth == 0 and expr.startswith(op, i):
            parts.append(expr[start:i])
            start = i + len(op)
    return [p.strip() for p in parts + [expr[start:]]]


def unquote(expr):
    """EXPR with its quoted strings' parentheses, |, & and # taken out, so they read as plain text."""
    return re.sub(r"'[^']*'", lambda m: re.sub(r"[()|&#]", "", m.group()), expr)


def no_pr(expr):
    """Whether the if EXPR is false on every pull request: each of its || operands has an && operand that says so."""
    def bare(e):  # without the parentheses around all of it
        e = e.strip()
        while e.startswith("(") and e.endswith(")"):
            depth = 0
            for i, c in enumerate(e):
                depth += (c == "(") - (c == ")")
                if depth == 0:
                    break
            if i != len(e) - 1:
                break
            e = e[1:-1].strip()
        return e
    expr = bare(re.sub(r"^\$\{\{(.*)\}\}$", r"\1", unquote(expr).strip()))
    depths = list(itertools.accumulate((c == "(") - (c == ")") for c in expr))
    if depths and (min(depths) < 0 or depths[-1]):  # unbalanced: could be anything
        return False
    off = {"github.event_name != 'pull_request'", "github.event_name == 'release'", "github.event_name == 'push'"}
    term = lambda t: t in off or (len(split(t, "||")) > 1 or len(split(t, "&&")) > 1) and no_pr(t)
    return all(any(term(bare(t)) for t in split(d, "&&")) for d in split(expr, "||"))


def pr_artifacts(yml):
    """release.yml's upload-artifact and download-artifact steps a pull request could run: the ones not under an if
    that leaves pull requests out, nor in a job that does or that needs one and has no if of its own that could run it
    anyway (cancelled(), always())."""
    _, blocks, needs = jobs_of(yml)
    # an if that goes on on the next lines (deeper than its key) counts as unknown, so as one that could run
    cond = lambda lines, n, col: "" if n + 1 < len(lines) and re.match(" {%d,}" % (col + 1), lines[n + 1]) else \
        re.sub(r"\s+#.*$", "", unquote(lines[n].split("if:", 1)[1]))
    job_if = {j: next((cond(lines, n, 4) for n, l in enumerate(lines) if l.startswith("    if: ")), "") for j, lines in blocks.items()}
    off = {j for j in blocks if job_if[j] and no_pr(job_if[j])}
    grew = True
    while grew:
        more = {j for j in blocks if j not in off and needs[j] & off and not re.search(r"(cancelled|always|failure|success)\(\)", job_if[j])}
        off |= more
        grew = bool(more)
    found = []
    for job, lines in blocks.items():
        for n, line in enumerate(lines):
            if job not in off and re.search(r"/(upload|download)-artifact@", line):
                i = max(i for i in range(n + 1) if lines[i].startswith("      - "))
                if not (lines[i].startswith("      - if: ") and no_pr(cond(lines, i, 8))):
                    found.append((job, line.strip()))
    return found


def self_test():
    yml = open(".forgejo/workflows/release.yml").read()
    run = lambda files, new=yml: select(files, yml, new)
    on = lambda groups: sorted(g for g, v in groups.items() if v)
    targets = lambda legs: sorted(l["target"] for l in legs)
    MCPB = [t for t in LEGS if t in LINUX | {"x86_64-pc-windows-gnu"}]
    LIN = [t for t in LEGS if t in LINUX]
    g, l, c = run(["packaging/chocolatey/plaintext/plaintext.nuspec"])
    assert on(g) == ["chocolatey"] and l == [] and c == [], (g, l, c)
    g, l, c = run(["packaging/snap/snapcraft.yaml"])
    assert on(g) == ["desktop", "snap"] and l == [] and c == ["x86_64-unknown-linux-musl"], (g, l, c)
    g, l, c = run(["packaging/mcp/manifest.json"])
    assert on(g) == ["mcpb"] and l == [] and c == MCPB, (g, l, c)
    g, l, c = run(["packaging/homebrew/plaintext.rb"])
    assert on(g) == [] and l == [] and c == [], (g, l, c)
    g, l, c = run(["packaging/release-build.sh"])
    assert on(g) == [] and targets(l) == sorted(ALL) and c == [], (g, l, c)
    g, l, c = run(["packaging/mcp/manifest.json", "packaging/check-build-dir.sh"])
    assert targets(l) == sorted(ALL) and c == MCPB, (l, c)
    g, l, c = run(["packaging/check-packages.sh"])
    assert on(g) == ["desktop", "packages"] and l == [] and c == LIN, (g, l, c)
    g, l, c = run(["packaging/release-pr-cli.sh"])
    assert on(g) == ["desktop", "mcpb", "packages", "snap"] and l == [] and c == MCPB, (g, l, c)
    g, l, c = run(["linux/packaging/check-appimage.sh"])
    assert on(g) == ["appimage", "desktop"] and l == [] and c == [], (g, l, c)
    g, l, c = run(["linux/packaging/check-aur.sh"])  # test-builds.yml's
    assert on(g) == [] and l == [] and c == [], (g, l, c)
    # the matrix release.yml falls back to (releases, pushes) is the same list of legs
    fallback = re.search(r"\|\| '(\[\{\"os\".*?\])'", yml).group(1)
    assert json.loads(fallback) == list(LEGS.values()), fallback
    _, blocks, needs = jobs_of(yml)
    assert needs["release"] == {"build", "mcpb", "packages-check", "appimage-check", "mac-app", "extension", "firefox-signed"} and needs["packages-check"] == {"packages"}
    # the desktop job's if, and each of its checks' steps, go by the outputs of the groups it checks for
    desktop = "\n".join(blocks["desktop"])
    for group in ("desktop", "packages", "appimage", "snap", "mcpb"):
        assert f"needs.changes.outputs.{group} == 'true'" in desktop, group
    for t in LEGS:
        assert (f"contains(needs.changes.outputs.cli, '{t}')" in desktop) == (t not in {"aarch64-apple-darwin", "x86_64-apple-darwin"}), t
    # A pull request uploads and downloads nothing, and the check catches an upload that comes back on pull requests
    assert pr_artifacts(yml) == [], pr_artifacts(yml)
    assert no_pr("${{ !cancelled() && ((github.event_name == 'release' && x) || github.event_name == 'push') }}")
    assert no_pr("(a || github.event_name == 'push') && github.event_name != 'pull_request'")
    assert not no_pr("github.event_name == 'release' || matrix.upload")
    assert not no_pr("(github.event_name == 'release') || (a && b)")
    assert not no_pr("a && (github.event_name != 'pull_request' || b)")
    assert not no_pr("github.event_name == 'push' && x == '(' || matrix.upload")
    assert not no_pr("github.event_name == 'push' && (a || b")
    upload = "      - if: github.event_name == 'release' || github.event_name == 'push' && runner.os != 'macOS'\n"
    assert yml.count(upload) == 1 and pr_artifacts(yml.replace(upload, upload[:-1] + " || matrix.upload\n")), upload
    wrapped = upload[:-1] + "\n          || matrix.upload\n"
    assert pr_artifacts(yml.replace(upload, wrapped)), wrapped
    # an upload whose files are missing fails its job, here and in test-builds.yml
    for f in (yml, open(".forgejo/workflows/test-builds.yml").read()):
        uploads = re.findall(r"/upload-artifact@.*\n        with:\n          if-no-files-found: error\n", f)
        assert uploads and len(uploads) == len(re.findall(r"^[^#\n]*/upload-artifact@", f, re.M)), "if-no-files-found: error on every upload"
    # the desktop job's checks run in the images of the jobs they stand in for, digest for digest
    images = re.findall(r'^      [A-Z]+_IMAGE: ("[^"]+@sha256:[a-f0-9]{64}")$', desktop, re.M)
    assert len(images) == 5 and all(yml.count(i) >= 2 for i in images), images
    _, blocks, needs = jobs_of("jobs:\n  a:  # one\n    run: x\n  b:\n    needs:\n      - a\n      - c\n    run: y\n")
    assert set(blocks) == {"a", "b"} and needs["b"] == {"a", "c"}, (blocks, needs)
    g, l, c = run(["apple/release.sh"])
    assert on(g) == ["mac"] and l == [] and c == [], (g, l, c)
    g, l, c = run(["apple/Plaintext/Settings.swift"])  # apple.yml's
    assert on(g) == [] and l == [] and c == [], (g, l, c)
    g, l, c = run(["docs/install"])
    assert on(g) == ["chocolatey"] and l == [] and c == [], (g, l, c)
    g, l, c = run(["packaging/something-new.sh"])
    assert all(g.values()) and targets(l) == sorted(ALL) and c == MCPB, (g, l, c)
    g, l, c = run(["linux/packaging/smoke.sh"])
    assert on(g) == ["appimage", "desktop", "packages", "ppa", "snap"] and l == [] and c == LIN, (g, l, c)
    # a workflow edit: the job, what it needs and what needs it
    edit = lambda job: yml.replace(f"\n  {job}:\n", f"\n  {job}:\n    timeout-minutes: 61\n", 1)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("ppa-check"))
    assert on(g) == ["ppa"] and l == [] and c == [], (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("ppa"))
    assert on(g) == ["ppa"] and l == [] and c == [], (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("packages-check"))
    assert on(g) == ["desktop", "packages"] and l == [] and c == LIN, (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("build"))
    assert on(g) == ["desktop", "mcpb", "packages", "snap"] and targets(l) == sorted(ALL) and c == MCPB, (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("desktop"))
    assert on(g) == ["appimage", "desktop", "mcpb", "packages", "snap"] and l == [] and c == MCPB, (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("mcpb"))
    assert on(g) == ["mcpb"] and l == [] and c == MCPB, (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], edit("homebrew"))  # a release-only job
    assert on(g) == [] and l == [] and c == [], (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], yml.replace("# Publishing", "# Making", 1))  # a comment
    assert on(g) == [] and l == [] and c == [], (g, l, c)
    g, l, c = run([".forgejo/workflows/release.yml"], yml.replace("\n  RUST: ", "\n  RUST: 9", 1))
    assert all(g.values()) and targets(l) == sorted(ALL) and c == MCPB, (g, l, c)
    print("ok")

main()
