"""原本の検査。3製品の突き合わせも行う。"""
import json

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
    if reader == "human":
        return True
    if reader == "ai":
        return all(allowed(value, p) for p in names(value))
    if reader == "index":
        return any(allowed(value, p) for p in names(value))
    return allowed(value, reader.removeprefix("ai:"))


def tighten(value, before, after):
    """元の変化のうち、送れなくなった分だけを伝える。ほかのプロバイダの値は変えない。"""
    return make({p: allowed(value, p) and not (allowed(before, p) and not allowed(after, p))
                 for p in names(value, before, after)})


def descendants(sources, root):
    found, todo = set(), [root]
    while todo:
        node = todo.pop()
        for name, parents in sources.items():
            if node in parents and name not in found:
                found.add(name)
                todo.append(name)
    return found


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


def differences(values, path, names_only=False):
    """製品ごとの形を比べ、違う項目を (場所, {製品: 形}) で返す。"""
    if len({text(v) for v in values.values()}) == 1:
        return []
    found = list(values.values())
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
            out.append(("形 " + path, " ".join("%s=%s" % (p, text(v)) for p, v in values.items())))
    return out
