"""Writes crates/rf-app/licenses/THIRD-PARTY-NOTICES.txt: the licence of every library built into Qomra's files program.

Run from the repository's root, with the crates downloaded:
    cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | python3 scripts/qamra_notices.py
Texts that are the same are written once, under all the libraries they belong to.
"""
import json
import pathlib
import re
import sys

OUT = pathlib.Path("crates/rf-app/licenses/THIRD-PARTY-NOTICES.txt")
meta = json.load(sys.stdin)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# what the program is linked with: no build scripts' and no tests' libraries
seen, todo = set(), [p["id"] for p in meta["packages"] if p["name"] == "rf-app"]
while todo:
    i = todo.pop()
    if i in seen:
        continue
    seen.add(i)
    todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

texts, without = {}, []
for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
    if p["source"] is None and p["name"].startswith(("rf-", "qamra-")):
        continue
    label = f'{p["name"]} {p["version"]} ({p["license"] or "see its licence file"})'
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and re.match(r"(licen[cs]e|copying|notice|unlicense|copyright)", f.name, re.I)]
    if not files:
        without.append((label, ", ".join(p["authors"]), p["repository"] or ""))
    for f in files:
        text = f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()
        # (the same licence with other line breaks is the same text)
        texts.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(label)

line = "=" * 80
out = ["Libraries built into Qomra's files program, and their licences.", ""]
for text, labels in sorted(texts.values(), key=lambda t: t[1][0].lower()):
    out += [line, *dict.fromkeys(labels), line, "", text, ""]
if without:
    out += [line, "These name their licence, but their packages carry no licence file:", line, ""]
    out += [" - ".join(x for x in w if x) for w in without]
OUT.parent.mkdir(exist_ok=True)
OUT.write_text("\n".join(out).rstrip() + "\n", "utf-8")
print(len(seen), "packages,", len(texts), "texts,", len(without), "without a file,", OUT.stat().st_size, "bytes")
