"""原本の検査。3製品の突き合わせも行う。使い方は README.md。"""
import argparse
import glob
import hashlib
import json
import os
import re
import runpy
import shutil
import subprocess
import sys
import tempfile
from contextlib import contextmanager

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bundle  # noqa: E402

PRODUCTS = ("wmh", "acz", "kbp")
REF = re.compile(r"\b(wmh|acz|kbp):([a-z_]+)/([0-9A-HJKMNP-TV-Z]{26})(?:@(\d+))?")
ULID = re.compile(r"[0-9A-HJKMNP-TV-Z]{26}")

# ---- AIに送ってよいかの計算（約束の4章。resync だけは5章） ----
PROVIDERS = ("claude", "codex", "agy")
OTHER = "*"  # 後から増えるプロバイダ。一括の all が効く


def names(*values):
    return sorted({*PROVIDERS, *(p for v in values for p in v.get("except", {}))}) + [OTHER]


def allowed(value, provider):
    return value.get("except", {}).get(provider, value["all"]) == "allow"


def make(table):
    """プロバイダごとの可否から、値を作る。"""
    base = "allow" if table[OTHER] else "deny"
    other = {p: "allow" if ok else "deny" for p, ok in table.items() if p != OTHER and ok != table[OTHER]}
    return {"all": base, "except": other}


def combine(values):
    """引き継ぎ：プロバイダごとに、元の中で最も厳しい値。"""
    return make({p: all(allowed(v, p) for v in values) for p in names(*values)})


def readable(value, reader):
    if reader in ("ai", "index"):
        return (all if reader == "ai" else any)(allowed(value, p) for p in names(value))
    return reader == "human" or allowed(value, reader.removeprefix("ai:"))


def tighten(value, before, after):
    """元の変化のうち、送れなくなった分だけを伝える。ほかのプロバイダの値は変えない。"""
    return make({p: allowed(value, p) and not (allowed(before, p) and not allowed(after, p))
                 for p in names(value, before, after)})


def descendants(sources, root):
    found = {root}
    while more := {n for n, parents in sources.items() if n not in found and found & set(parents)}:
        found |= more
    return found - {root}


def propagate(start, sources, steps):
    """1件を変えるたびに、直接か間接に元にした記録のすべてへ、同じ変化を当てる。手順ごとの値を返す。"""
    values, after = dict(start), []
    for step in steps:
        root, new = step["of"], step["value"]
        old, values[root] = values[root], new
        for name in descendants(sources, root):
            values[name] = tighten(values[name], old, new)
        after.append(dict(values))
    return after


def session(own, sources, lines):
    """指定した値、元として挙げたもの、会話の値のファイルの全部の行を合わせる。"""
    return combine([own, *sources, *(line["ai"] for line in lines)])


def resync(known, now, derived):
    """5章：確かめ直した値は、厳しくなる向きだけを取り込む。"""
    keep = combine([known, now])
    return keep, tighten(derived, known, keep)


# ---- 同じ名前の形（項目5） ----
ABSENT = "なし"
FORMS = ("type", "anyOf", "oneOf", "allOf", "const", "enum")


def shape(defs, node, shared, seen=()):
    """説明を除いた形。参照（*_ref）と、自分で比べる共通の名前は、名前のまま。ほかの $ref は中身に置き換える。"""
    if isinstance(node, list):
        return [shape(defs, x, shared, seen) for x in node]
    if not isinstance(node, dict):
        return node
    if "$ref" in node:
        name = node["$ref"].split("/")[-1]
        keep = name.endswith("_ref") or name in shared or name in seen
        return name if keep else shape(defs, defs[name], shared, (*seen, name))
    out = {}
    for key, value in node.items():
        if key == "description":
            continue
        if key in ("required", "enum"):
            out[key] = sorted(value, key=text)
        elif key == "properties":  # 項目名の description は、項目であって説明ではない
            out[key] = {name: shape(defs, x, shared, seen) for name, x in value.items()}
        else:
            out[key] = shape(defs, value, shared, seen)
    return out


def text(value):
    return value if value == ABSENT else json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def short(value):
    """長い形は、先頭と照合値にする。"""
    full = text(value).replace(ULID.pattern, "ULID")
    return full if len(full) <= 120 else "%s…#%s" % (full[:80], hashlib.sha256(full.encode("utf-8")).hexdigest()[:12])


def alternatives(values, path):
    """enum の値と、単純な「どれか」は、{製品: 選択肢の集まり} にする。ほかは None。"""
    if ABSENT in values.values():
        return None
    if not path.endswith(".enum"):
        if not any(isinstance(v, dict) and set(v) == {"anyOf"} for v in values.values()):
            return None
        values = {p: v["anyOf"] if isinstance(v, dict) and set(v) == {"anyOf"} else [v] for p, v in values.items()}
        if any(isinstance(x, dict) and {"properties", "items", "anyOf"} & set(x) for v in values.values() for x in v):
            return None
    return {p: {text(x): x for x in v} for p, v in values.items()}


def label(choice):
    """選択肢の呼び名。パターンと参照の名前は、そのまま書く。"""
    if isinstance(choice, dict) and set(choice) <= {"type", "pattern"}:
        choice = choice.get("pattern", "null" if choice.get("type") == "null" else choice)
    return choice.replace(ULID.pattern, "ULID") if isinstance(choice, str) else short(choice)


def differences(values, path, names_only=False):
    """製品ごとの形を比べ、違う項目を (場所, {製品: 形}) で返す。"""
    if len({text(v) for v in values.values()}) == 1:
        return []
    found = list(values.values())
    sets = None if names_only else alternatives(values, path)
    if sets:  # 1つずつ比べる。直った分だけが、違いから消える
        every = {key: x for v in sets.values() for key, x in v.items()}
        return [("%s %s" % (path, label(x)), {p: "あり" if key in v else "なし" for p, v in sets.items()})
                for key, x in sorted(every.items()) if not all(key in v for v in sets.values())]
    if all(isinstance(v, dict) for v in found) and (names_only or len({tuple(k for k in FORMS if k in v) for v in found}) == 1):
        keys = sorted({k for v in found for k in v})
        return [d for k in keys for d in differences({p: v.get(k, ABSENT) for p, v in values.items()},
                                                     path + "." + k, not names_only and k == "properties")]
    if all(isinstance(v, list) and any(isinstance(x, (dict, list)) for x in v) for v in found) and len({len(v) for v in found}) == 1:
        return [d for i in range(len(found[0])) for d in differences({p: v[i] for p, v in values.items()}, "%s[%d]" % (path, i))]
    return [(path, values)]


def shape_differences(defs):
    """2製品以上にある同じ名前の形の違い。defs は {製品: $defs}。"""
    owners = {n: [p for p in defs if n in defs[p]] for n in sorted({n for d in defs.values() for n in d})}
    shared = {n for n, ps in owners.items() if len(ps) > 1}
    out = []
    for name in sorted(shared):
        for path, values in differences({p: shape(defs[p], defs[p][name], shared) for p in owners[name]}, name):
            out.append(("形 " + path, " ".join("%s=%s" % (p, v if v in ("あり", "なし") else short(v)) for p, v in values.items())))
    return out


def read(*parts):
    with open(os.path.join(HERE, *parts), encoding="utf-8") as fh:
        return fh.read()


def load(*parts):
    return json.loads(read(*parts))


def examples(product):
    """(HERE からの名前, 中身の文字列)"""
    folder = os.path.join(HERE, product + "-io", "examples")
    for name in sorted(os.listdir(folder)):
        if name.endswith(".json"):
            yield "%s-io/examples/%s" % (product, name), read(folder, name)


def run(script, folder):
    """失敗したら、出力の終わりを返す。"""
    done = subprocess.run([sys.executable, "-I", "-B", "-X", "utf8", script], cwd=folder,
                          capture_output=True, encoding="utf-8", errors="replace", timeout=600)
    if done.returncode:
        tail = (done.stdout + done.stderr).strip().splitlines()[-8:]
        return "\n      ".join(["%s/%s が失敗（終了コード %d）" % (os.path.basename(folder), script, done.returncode), *tail])


@contextmanager
def scratch():
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as top:
        work = os.path.join(top, "contracts")
        shutil.copytree(HERE, work, ignore=shutil.ignore_patterns("__pycache__"))
        yield work


# 項目1〜7。(調べた件数, 不合格の内容, 知らせ) を返す。3〜5の不合格の内容は (場所, 違い)。
def product_checks():
    count, bad = 0, []
    with scratch() as work:
        for product in PRODUCTS:
            folder = os.path.join(work, product + "-io")
            for script in ("check.py", "test_check.py"):
                if script == "check.py" or os.path.exists(os.path.join(folder, script)):
                    count += 1
                    bad += filter(None, [run(script, folder)])
    return count, bad, []


def made(name):
    return name.endswith(".schema.json") or name in ("ops.json", "visibility-cases.json") or name.startswith("examples/")


def generated_files():
    count, bad = 0, []
    with scratch() as work:
        for product in PRODUCTS:
            folder = os.path.join(work, product + "-io")
            kept = {n: bundle.digest(b) for n, b in bundle.files(folder).items() if made(n)}
            count += len(kept)
            for name in kept:  # 消してから作り直すと、作る道具が作らないファイルも分かる
                os.remove(os.path.join(folder, name))
            scripts = [os.path.basename(p) for p in glob.glob(os.path.join(glob.escape(folder), "make*.py"))]
            bad += filter(None, [run(s, folder) for s in sorted(scripts, key=lambda s: ("schema" not in s, s))])
            now = {n: bundle.digest(b) for n, b in bundle.files(folder).items() if made(n)}
            words = {"変わった": "内容が違う", "足りない": "余分（作る道具が作らない）", "余分": "足りない（原本にない）"}
            bad += ["%s: %s-io/%s" % (words[kind], product, name) for kind, name in bundle.differences(kept, now)]
    return count, bad, []


def section(document, heading):
    found = re.search(r"^%s.*?$(.*?)(?=^%s |\Z)" % (heading, heading.split()[0]), document, re.M | re.S)
    if not found:
        raise ValueError("約束に見出しがない: " + heading)
    return found.group(1)


def rows(document):
    return [line.split("|")[1:-1] for line in document.splitlines() if line.startswith("|")]


def exit_table(contract):
    """約束の1章から、{記号: 終了コード} を作る。"""
    chapter = section(contract, "## 1")
    table = {s: "1" for cells in rows(section(chapter, "### 断る理由")) for s in re.findall(r"`(\w+)`", cells[0])}
    for cells in rows(chapter.split("### 断る理由")[0]):
        if cells[0].strip() in ("2", "3", "4"):
            table.update((s, cells[0].strip()) for s in re.findall(r"`(\w+)`", cells[1]))
    return {**table, "ok": "0"}


def contract_operations(contract):
    """約束の6章の表の1列目から、製品ごとの操作の名前を作る。"""
    out = {}
    for product in PRODUCTS:
        operations = out[product] = set()
        for cells in rows(section(section(contract, "## 6"), "### " + product.upper())):
            for span in re.findall(r"`([^`]+)`", cells[0]):
                first, *others = re.sub(r"<[^>]*>|\[[^\]]*\]|\.\.\.| --.*", "", span).strip().split("・")
                operations.update([first.strip()], (" ".join(first.split()[:-1] + [o.strip()]) for o in others))
        if not operations:
            raise ValueError("約束の6章に操作がない: " + product)
    return out


def versions_and_operations():
    contract, version = read("COMMON-CONTRACT.md"), load("bundle.json")["contract"]
    table, listed, count, bad, notes = exit_table(contract), contract_operations(contract), 0, [], []
    for product in PRODUCTS:
        ops = load(product + "-io", "ops.json")
        versions = [(product + "-io/ops.json", ops.get("contract"))]
        for name, body in examples(product):
            stdout = json.loads(body).get("stdout")
            if isinstance(stdout, dict) and "contract" in stdout:
                versions.append((name, stdout["contract"]))
        bad += [("約束の版 " + n, "%s（bundle.json は %s）" % (v, version)) for n, v in versions if v != version]
        for code, symbols in ops["exit_codes"].items():
            for symbol in symbols:
                if table.get(symbol) != code:
                    bad.append(("終了コード %s %s" % (product, symbol), "%s は %s、約束は %s" % (product, code, table.get(symbol, "記号がない"))))
        have = {o["op"] for o in ops["ops"]}
        bad += [("操作 %s %s" % (product, o), "約束の6章にあり、ops.json にない") for o in sorted(listed[product] - have)]
        if have - listed[product]:
            notes.append("ops.json だけにある操作（%s）: %s" % (product, "、".join(sorted(have - listed[product]))))
        count += len(versions) + len(listed[product])
    return count, bad, notes


def walk(value):
    yield value
    if isinstance(value, dict):
        value = [*value, *value.values()]
    if isinstance(value, (list, tuple, set)):
        for item in value:
            yield from walk(item)


def owned(product):
    """持ち主の例と world.py にある {ID: 版の集まり}。"""
    ids = {}

    def collect(value):
        for match in REF.finditer(value):
            if match[1] == product:
                ids.setdefault(match[3], set()).update([int(match[4])] if match[4] else [])

    for _, body in examples(product):
        collect(body)
    world = os.path.join(HERE, product + "-io", "world.py")
    if os.path.exists(world):
        for value in walk({k: v for k, v in runpy.run_path(world).items() if not k.startswith("__")}):
            if isinstance(value, str):
                collect(value)
                if ULID.fullmatch(value):
                    ids.setdefault(value, set())
            elif isinstance(value, dict) and isinstance(value.get("id"), str) and isinstance(value.get("version"), int):
                ids.setdefault(value["id"], set()).update(range(1, value["version"] + 1))
    return ids


def references():
    known_ids = {p: owned(p) for p in PRODUCTS}
    used = {(p, m[1], m[0], m[3], m[4]) for p in PRODUCTS for _, body in examples(p) for m in REF.finditer(body) if m[1] != p}
    bad = []
    for user, owner, ref, key, version in sorted(used, key=lambda u: u[:3]):
        where = "参照 %s→%s %s" % (user, owner, ref)
        if key not in known_ids[owner]:
            bad.append((where, "持ち主の例にも world.py にもない"))
        elif version and int(version) not in known_ids[owner][key]:
            bad.append((where, "この版が、持ち主の例にも world.py にもない"))
    return len(used), bad, []


def shapes():
    defs = {p: load(p + "-io", p + ".schema.json")["$defs"] for p in PRODUCTS}
    shared = {n for p in PRODUCTS for n in defs[p] if sum(n in d for d in defs.values()) > 1}
    return len(shared), shape_differences(defs), []


def same(a, b):
    return all(allowed(a, p) == allowed(b, p) for p in names(a, b))


# 種類ごとの (約束からの計算, 試験データの答え, 比べ方)
SOLVERS = {
    "combine": (lambda c: combine(c["in"]), lambda c: c["out"], same),
    "readable": (lambda c: readable(c["value"], c["for"]), lambda c: c["out"], lambda a, b: a == b),
    "tighten": (lambda c: tighten(c["value"], c["before"], c["after"]), lambda c: c["out"], same),
    "propagate": (lambda c: propagate(c["start"], c["from"], c["steps"]), lambda c: c["after"],
                  lambda a, b: [sorted(x) for x in a] == [sorted(y) for y in b] and all(same(x[k], y[k]) for x, y in zip(a, b) for k in x)),
    "session": (lambda c: session(c["own"], c["from"], c["lines"]), lambda c: c["out"], same),
    "resync": (lambda c: resync(c["known"], c["now"], c["derived_before"]), lambda c: (c["keep"], c["derived_after"]),
               lambda a, b: all(map(same, a, b))),
}


def visibility_cases():
    data, count, bad = load("kbp-io", "visibility-cases.json"), 0, []
    for kind, cases in data.items():
        if not isinstance(cases, list):
            continue
        if kind not in SOLVERS:
            bad.append("解き方がない種類: " + kind)
            continue
        solve, answer, equal = SOLVERS[kind]
        for index, case in enumerate(cases):
            count += 1
            got, expected = solve(case), answer(case)
            if not equal(got, expected):
                bad.append("%s %s: 試験データは %s、約束からの計算は %s（入力 %s）"
                           % (kind, case.get("name", index), text(expected), text(got), text(case)))
    return count, bad, ["resync は4章に決まりがないので、5章の「厳しくなる向きだけを取り込む」で解く"]


def tag():
    number = load("bundle.json")["bundle"]
    source = bundle.tagged(number)
    if source is None:
        return 0, [], ["タグ contracts-%s はまだないので、これから付ける番号として通す" % number]
    now = bundle.files(HERE)
    bad = ["%s: %s" % d for d in bundle.differences(*({n: bundle.digest(b) for n, b in f.items()} for f in (source, now)))]
    return len(now), bad + (["contracts-%s と中身が違うので、番号を上げる（bundle.json は %s のまま）" % (number, number)] if bad else []), []


ITEMS = [("製品の検査", product_checks), ("作る道具の結果", generated_files), ("版、終了コード、操作", versions_and_operations),
         ("ほかの製品の参照", references), ("同じ名前の形", shapes), ("公開範囲の計算", visibility_cases), ("番号とタグ", tag)]
KNOWN_ITEMS = (3, 4, 5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allow-untagged", action="store_true", help="番号とタグの照合（項目7）を飛ばす")
    args = parser.parse_args()
    found, checked_all = set(), True
    known = {pair: e.get("理由", "") for e in load("known.json") for pair in e["違い"].items()}
    errors = ["理由がない: %s" % where for (where, _), reason in known.items() if not reason.strip()]
    failed = bool(errors)
    for number, (title, function) in enumerate(ITEMS, 1):
        if number == 7 and args.allow_untagged:
            print("[7] %s: 飛ばした（--allow-untagged）" % title)
            continue
        try:
            count, bad, notes = function()
        except Exception as error:  # 一つの項目が調べられなくても、ほかは調べる
            count, bad, notes = 0, ["調べられない: %r" % error], []
            checked_all = checked_all and number not in KNOWN_ITEMS
        passed = 0
        if number in KNOWN_ITEMS:
            found.update(f for f in bad if isinstance(f, tuple))
            passed = sum(f in known for f in bad)
            bad = [f if isinstance(f, str) else "%s: %s" % f for f in bad if f not in known]
        failed = failed or bool(bad)
        print("[%d] %s: %s（調べた %d、不合格 %d、known.json で通した %d）"
              % (number, title, "不合格" if bad else "合格", count, len(bad), passed))
        for line in bad + notes:
            print("    " + line)
    if checked_all:
        errors += ["もう無い違いが残っている: %s: %s" % key for key in known if key not in found]
    for line in errors:
        print("known.json: " + line)
    failed = failed or bool(errors)
    print("結果: " + ("不合格" if failed else "合格"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
