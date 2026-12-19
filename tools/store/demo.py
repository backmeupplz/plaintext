#!/usr/bin/env python3
"""The store screenshots' demo items in another language (tools/store/demo.json): prints the `pt` commands
(the screenshot scripts' CLI function) that rename them from one language's names to another's.
  eval "$(python3 tools/store/demo.py FROM TO [--family])"
--family is for the Mac and Android sets: it also renames the shared Family vault and its Electricity item, and gives
GitHub its one-time code. GitHub and Old forum, the items the shots open, are added afresh rather than renamed or
retagged, which would show on them as a previous version."""
import json, os, shlex, sys

names = json.load(open(os.path.join(os.path.dirname(__file__), "demo.json")))
a, b = names[sys.argv[1]], names[sys.argv[2]]
cmds = [(["edit", a["wifi"], "--title", b["wifi"], "--notes", b["note"]], ("wifi", "note")), (["rm", a["forum"], "--for-good"], ("forum",)),
        (["add", b["forum"], "--username", "alice", "--url", "http://forum.example", "--password"], ("forum",)),
        (["tag", "rename", a["work"], b["work"]], ("work",)), (["rm", "GitHub", "--for-good"], ("work",)),
        (["add", "GitHub", "--username", "octo.alice", "--url", "https://github.com", "--generate", "--tag", b["work"]]
         + ["--totp"] * ("--family" in sys.argv), ("work",)),
        (["tag", "rename", a["finance"], b["finance"]], ("finance",))]
if "--family" in sys.argv:
    cmds += [(["vault", "rename", a["family"], b["family"]], ("family",)), (["edit", a["electricity"], "--title", b["electricity"]], ("electricity",)),
             (["tag", "rename", a["bills"], b["bills"]], ("bills",))]
for c, keys in cmds:
    if any(a[k] != b[k] for k in keys):  # pt-BR and pt-PT share some names, and a tag can't be renamed onto itself
        print("pt " + " ".join(map(shlex.quote, c)) + " >/dev/null")
