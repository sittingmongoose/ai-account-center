import hashlib, re, subprocess, sys

repo, commit = sys.argv[1], sys.argv[2]
git = lambda *a: subprocess.run(["git", "-C", repo, *a], capture_output=True, check=True).stdout
rust = git("show", f"{commit}:crates/aac-xtask/src/build.rs").decode()
listed = lambda name: re.findall(r'"([^"]+)"', re.search(r"const " + name + r": &\[&str\] = &\[(.*?)\];", rust, re.S).group(1))
crates, embedded = listed("CRATES"), listed("EMBEDDED")
tree = set(git("ls-tree", "-r", "--name-only", commit).decode().splitlines())
reader = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)


def content(path):
    reader.stdin.write(f"{commit}:{path}\n".encode())
    reader.stdin.flush()
    size = int(reader.stdout.readline().split()[2])
    return reader.stdout.read(size + 1)[:-1]


def lock(text):
    packages = []
    for block in text.split("[[package]]")[1:]:
        field = lambda k: (re.search(rf'^{k} = "([^"]*)"', block, re.M) or [None, ""])[1]
        deps = re.search(r"^dependencies = \[(.*?)^\]", block, re.S | re.M)
        packages.append((field("name"), field("version"), field("source"), field("checksum"), re.findall(r'"([^"]+)"', deps[1]) if deps else []))
    names = {c.rsplit("/")[-1] for c in crates}
    seen, stack = {}, [p for p in packages if p[0] == "aac-agent" and not p[2]]
    assert len(stack) == 1
    while stack:
        p = stack.pop()
        k = "\0".join(p[:3])
        if k in seen:
            continue
        deps, lost = set(), set()
        for spec in p[4]:
            part = spec.split(" ", 2)
            hit = [q for q in packages if q[0] == part[0] and (len(part) < 2 or q[1] == part[1]) and (len(part) < 3 or q[2] == part[2].strip("()"))]
            if len(hit) != 1:
                lost.add("unresolved\t" + spec)
                continue
            if not hit[0][2] and hit[0][0] not in names:
                continue
            deps.add("dep\t" + "\t".join(hit[0][:3]))
            stack.append(hit[0])
        seen[k] = (p, deps, lost)
    out = []
    for k in sorted(seen):
        p, deps, lost = seen[k]
        out += ["package\t" + "\t".join(p[:4]), *sorted(deps), *sorted(lost)]
    return "\n".join(out) + "\n"


def digest(kind):
    base = {"agent": "", "cursor": "native/aac-cursor-account/", "usage": "native/aac-usage/"}[kind]
    files = {f: base + f for f in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml")}
    if kind == "agent":
        files.update({f: f for f in tree for c in crates if f.startswith(c + "/") and ("/" not in f[len(c) + 1:] or f.startswith(c + "/src/"))})
        files.update({f: f for f in embedded})
    else:
        files.update({f[len(base):]: f for f in tree if f.startswith(base + "src/")})
        if kind == "cursor":
            for d in ("aac-files", "aac-core", "aac-num"):
                files.update({"../../" + f: f for f in tree if f == f"crates/{d}/Cargo.toml" or f.startswith(f"crates/{d}/src/")})
    h = hashlib.sha256()
    for rel in sorted(files):
        if files[rel] not in tree:
            assert kind == "agent", files[rel]
            continue
        text = content(files[rel]).replace(b"\r\n", b"\n")
        h.update(rel.encode() + b"\0" + (lock(text.decode()).encode() if kind == "agent" and rel == "Cargo.lock" else text) + b"\0")
    return h.hexdigest()


for kind in ("agent", "cursor", "usage"):
    print(commit[:9], kind, digest(kind)[:16])
