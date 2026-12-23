"""原本の検査（contracts/check_all.py）の試験。小さな架空の原本を作り、項目ごとに壊して不合格を確かめる。"""
import copy
import importlib.util
import json
import shutil
import tempfile
import unittest
from pathlib import Path

from test_bundle import CONTRACTS, git, python, write

TASK, THREAD, ONLY_IN_WORLD, NOWHERE = ("01" + c * 24 for c in "ABCD")
TEXT = """# 約束（1.0）
## 1　呼び出し方
| 0 | 成功 |
| 1 | 次に当たらない記号すべて |
| 2 | 使い方の誤り。`invalid_input` |
| 3 | 今は使えない。`busy` |
| 4 | 内部の異常。`internal` |
### 断る理由
| `invalid_input` | 入力の形が違う |
| `not_found` | 存在しない |
| `busy`、`internal` | 混雑、内部の異常 |
## 6　操作の一覧
### WMH
| `resolve`、`show <参照>...` | `--for` で読む |
| `task add・edit` | Task |
### ACZ
| `thread read <参照>` | 読む |
### KBP
| `open <参照> --level 1..5` | 読む |
"""
EXITS = {"0": ["ok"], "1": ["not_found"], "2": ["invalid_input"], "3": ["busy"], "4": ["internal"]}
ALLOW, DENY = {"all": "allow"}, {"all": "allow", "except": {"codex": "deny"}}
CASES = {
    "contract": "1.0",
    "combine": [{"in": [ALLOW, DENY], "out": DENY}],
    "readable": [{"value": DENY, "for": who, "out": False} for who in ("ai", "ai:", "agent")],  # C6：分からない相手はai
    "tighten": [{"value": ALLOW, "before": ALLOW, "after": DENY, "out": DENY}],
    "propagate": [{"name": "一段", "start": {"R": ALLOW, "K": ALLOW}, "from": {"K": ["R"]},
                   "steps": [{"op": "source", "of": "R", "value": DENY}], "after": [{"R": DENY, "K": DENY}]}],
    "session": [{"name": "読んだ後", "own": ALLOW, "from": [], "lines": [{"ai": DENY}], "out": DENY}],
    "resync": [{"name": "戻った", "known": DENY, "now": ALLOW, "derived_before": DENY, "keep": DENY, "derived_after": DENY}],
    "parse": [{"name": "同じ鍵が二度ある", "text": '{"all":"deny","all":"allow"}', "ok": False},
              {"name": "個別の指定", "text": '{"all":"allow","except":{"codex":"deny"}}', "ok": True, "value": DENY}],
}


def product(name, ops, refs):
    return {"ops.json": {"contract": "1.0", "exit_codes": copy.deepcopy(EXITS), "ops": [{"op": o} for o in ops]},
            name + ".schema.json": {"$defs": {"more": {"type": "object", "properties": {"limited": {"type": "integer"}}},
                                              "page": {"type": "object", "properties": {"more": {"$ref": "#/$defs/more"}}}}},
            "examples/a.json": {"stdout": {"contract": "1.0", "refs": refs}}}


DATA = {
    "wmh": product("wmh", ["version", "resolve", "show", "task add", "task edit"],
                   ["wmh:task/%s@2" % TASK, "acz:thread/%s#turn=1" % THREAD]),
    "acz": product("acz", ["thread read"], ["acz:thread/%s" % THREAD, "wmh:task/%s@2" % TASK]),
    "kbp": {**product("kbp", ["open"], ["wmh:task/%s@2" % TASK, "wmh:doc/%s@3" % ONLY_IN_WORLD]),
            "visibility-cases.json": CASES},
}
MAKE = '''import json, os
HERE = os.path.dirname(os.path.abspath(__file__))
for name, content in json.loads(%r).items():
    path = os.path.join(HERE, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\\n") as fh:
        json.dump(content, fh, ensure_ascii=False)
'''


def loaded():
    spec = importlib.util.spec_from_file_location("check_all_under_test", CONTRACTS / "check_all.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CheckAllTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name)
        self.root = self.repo / "contracts"
        self.root.mkdir()
        for name in ("bundle.py", "check_all.py"):
            shutil.copy(CONTRACTS / name, self.root / name)
        write(self.root / "COMMON-CONTRACT.md", TEXT)
        write(self.root / "bundle.json", '{"bundle": "1.0-r1", "contract": "1.0"}\n')
        write(self.root / "known.json", "[]\n")
        write(self.root / "wmh-io" / "world.py", 'open(__file__ + ".ran", "w").close()\n'
              'W = {"N": {"kind": "doc", "id": "%s", "version": 3}}\n' % ONLY_IN_WORLD)
        self.data = copy.deepcopy(DATA)
        for name in self.data:
            write(self.root / (name + "-io") / "check.py", "")
            self.build(name)
        write(self.root / "wmh-io" / "test_check.py", "")
        git(self.repo, "init", "-q")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "原本")
        git(self.repo, "tag", "contracts-1.0-r1")

    def build(self, name):
        """作る道具を書き直して流し、生成物をそろえる。"""
        make = self.root / (name + "-io") / "make.py"
        write(make, MAKE % json.dumps(self.data[name]))
        code, out = python(make)
        self.assertEqual(code, 0, out)

    def check(self, *args):
        return python(self.root / "check_all.py", *args)

    def failing(self, item, *words):
        """タグとの照合を飛ばして流し、指定の項目だけが不合格になることを確かめる。"""
        code, out = self.check("--allow-untagged")
        self.assertEqual(code, 1, out)
        failed = [line.split()[0] for line in out.splitlines() if line.startswith("[") and ": 不合格（" in line]
        self.assertEqual(failed, ["[%s]" % item], out)
        for word in words:
            self.assertIn(word, out)
        return out

    def passing(self, *args):
        code, out = self.check(*args)
        self.assertEqual(code, 0, out)
        return out

    def example(self, name):
        return self.data[name]["examples/a.json"]["stdout"]

    def test_clean_source_passes(self):
        out = self.passing()
        self.assertIn("ops.json だけにある操作（wmh）: version", out)
        self.assertFalse((self.root / "wmh-io" / "world.py.ran").exists())  # C5：写しの側で実行する

    def test_item1_product_checks(self):
        for script in ("check.py", "test_check.py"):
            write(self.root / "wmh-io" / script, "raise SystemExit('壊れた例')\n")
            self.failing(1, "wmh-io/" + script, "壊れた例")
            write(self.root / "wmh-io" / script, "")

    def test_item2_generated_files(self):
        for name, content, word in (("a.json", "{}", "内容が違う"), ("b.json", "{}", "余分"), ("a.json", None, "足りない")):
            path = self.root / "acz-io" / "examples" / name
            path.unlink() if content is None else write(path, content)
            before = {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
            code, out = self.check("--allow-untagged")
            self.assertIn("[2] 作る道具の結果: 不合格", out)
            self.assertIn(word, out)
            self.assertEqual({p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}, before)  # 原本は書き換えない
            path.unlink(missing_ok=True)
            self.build("acz")

    def test_item3_contract_version(self):
        self.example("acz")["contract"] = "0.9"
        del self.example("kbp")["contract"]  # C1：版のない返事
        self.build("acz")
        self.build("kbp")
        self.failing(3, "約束の版", "acz-io/examples/a.json", "kbp-io/examples/a.json")

    def test_item3_exit_codes(self):
        self.data["kbp"]["ops.json"]["exit_codes"] = {"1": ["busy", "unknown_code"]}
        self.build("kbp")
        self.failing(3, "終了コード kbp busy", "終了コード kbp unknown_code", "終了コード kbp ok")

    def test_item3_operations(self):
        self.data["wmh"]["ops.json"]["ops"] = [{"op": o} for o in ("resolve", "show", "task add")]
        self.build("wmh")
        self.failing(3, "操作 wmh task edit")

    def test_item4_references(self):  # IGK-1：参照は、どの製品でも同じ対象の同じ版
        wrong = ["wmh:task/%s@9" % TASK, "wmh:doc/%s@4" % ONLY_IN_WORLD, "wmh:doc/%s@2" % TASK, "wmh:task/%s@1" % ONLY_IN_WORLD]
        self.example("kbp")["refs"] += wrong  # C2：種類とIDの組で照合する
        self.build("kbp")
        self.failing(4, *wrong)
        write(self.root / "kbp-io" / "examples" / "b.json", '{"ref": "\\u0061cz:thread/%s"}' % NOWHERE)  # C2：読み解いた値を調べる
        self.assertIn("参照 kbp→acz acz:thread/" + NOWHERE, self.check("--allow-untagged")[1])

    def test_item5_shapes_and_known(self):
        defs = self.data["acz"]["acz.schema.json"]["$defs"]
        defs["more"]["description"] = "説明の違いは見ない"
        self.build("acz")
        self.passing("--allow-untagged")
        defs["more"]["properties"]["limited"]["minimum"] = 0
        self.build("acz")
        out = self.failing(5, "形 more.properties.limited.minimum")
        self.assertNotIn("形 page", out)  # 違いは、定義の所で1回だけ数える
        entry = {"理由": "約束の1章", "違い": {"形 more.properties.limited.minimum": "wmh=なし acz=0 kbp=なし"}}
        write(self.root / "known.json", json.dumps([entry], ensure_ascii=False))
        self.passing("--allow-untagged")
        write(self.root / "known.json", json.dumps([{**entry, "理由": ""}], ensure_ascii=False))
        code, out = self.check("--allow-untagged")
        self.assertEqual(code, 1, out)
        self.assertIn("理由がない", out)
        del defs["more"]["properties"]["limited"]["minimum"]
        self.build("acz")
        write(self.root / "known.json", json.dumps([entry], ensure_ascii=False))
        code, out = self.check("--allow-untagged")
        self.assertEqual(code, 1, out)
        self.assertIn("もう無い違い", out)

    def test_item5_values_are_compared_one_by_one(self):
        word, number, null = {"type": "string"}, {"type": "string", "pattern": "^[0-9]+$"}, {"type": "null"}
        for name, kind, who in (("wmh", ["a", "b"], word), ("acz", ["a", "c"], {"anyOf": [word, null]}), ("kbp", ["a"], {"anyOf": [word, number]})):
            self.data[name][name + ".schema.json"]["$defs"].update(kind={"enum": kind}, who=who)
            self.build(name)
        self.failing(5, '形 kind.enum "b": wmh=あり acz=なし kbp=なし', '形 kind.enum "c": wmh=なし acz=あり kbp=なし',
                     "形 who null: wmh=なし acz=あり kbp=なし", "形 who ^[0-9]+$: wmh=なし acz=なし kbp=あり")

    def test_item5_compares_everything(self):  # C3：違いの内容から、情報を捨てない
        module = loaded()
        typed, other = {"type": "string", "pattern": "^a$"}, {"type": "string", "pattern": "^b$"}
        deep = {"type": "object", "properties": {"x" * 90: {"type": "integer"}}}
        base = {"wmh": {"n": {"anyOf": [typed, deep]}, "u": {"$ref": "#/$defs/n"}, "r": {"$ref": "#/$defs/one_ref"}, "one_ref": typed,
                        "p": {"anyOf": [{"type": "string", "pattern": "^[0-9A-HJKMNP-TV-Z]{26}$"}, typed]}},
                "kbp": {"n": {"anyOf": [other]}, "u": {"$ref": "#/$defs/n"}, "r": {"$ref": "#/$defs/n"}, "p": {"anyOf": [other]}}}
        before = module.shape_differences(base)
        for where, value in ((("n", "anyOf", 0), {"pattern": "^a$"}), (("u",), {"$ref": "#/$defs/n", "maxLength": 3}),
                             (("one_ref",), {"pattern": "^a$"}), (("n", "anyOf", 1, "properties", "x" * 90), {"type": "string"}),
                             (("p", "anyOf", 0), {"type": "string", "pattern": "^ULID$"})):
            changed = copy.deepcopy(base)
            node = changed["wmh"]
            for key in where[:-1]:
                node = node[key]
            node[where[-1]] = value
            self.assertNotEqual(module.shape_differences(changed), before, where)
        # 名前と直書きを比べる場所は、名前の中身が全製品で同じように変わっても気づく
        named = {"wmh": {"t": typed, "s": {"$ref": "#/$defs/t"}}, "kbp": {"t": typed, "s": other}}
        loose = copy.deepcopy(named)
        loose["wmh"]["t"] = loose["kbp"]["t"] = {"pattern": "^a$"}
        self.assertNotEqual(module.shape_differences(loose), module.shape_differences(named))

    def test_item5_references(self):
        module, typed, flag, null = loaded(), {"type": "string"}, {"type": "boolean"}, {"type": "null"}
        for ref in ("#/$defs/t/properties/x", "other.json#/$defs/t", "#/definitions/t", "t", "#/$defs/none"):  # 定義の全体だけ
            with self.assertRaises((ValueError, KeyError), msg=ref):
                module.shape_differences({p: {"t": typed, "u": {"$ref": ref}} for p in ("wmh", "kbp")})
        box = {"type": "object", "properties": {"ok": flag}}  # 項目名や列挙の値が、定義の名前と同じでも参照ではない
        defs = {"wmh": {"ok": flag, "changed": flag, "e": {"enum": ["a"]}, "s": {"type": "object", "properties": {"x": box}}},
                "kbp": {"ok": flag, "changed": flag, "e": {"enum": ["a", "changed", "ok"]}, "s": {"type": "object", "properties": {}}}}
        self.assertNotIn("#", str(module.shape_differences(defs)))
        defs = {"wmh": {"t": typed, "u": {"anyOf": [{"$ref": "#/$defs/t"}, null]}},
                "kbp": {"t": typed, "u": {"anyOf": [{"type": "integer"}, null]}}}
        before = module.shape_differences(defs)
        defs["wmh"]["t"] = defs["kbp"]["t"] = {"type": "string", "maxLength": 3}
        self.assertNotEqual(module.shape_differences(defs), before)  # 相手が参照しない名前は、中身も違いに入る

    def test_item6_values_are_complete(self):
        self.data["kbp"]["visibility-cases.json"] = cases = copy.deepcopy(CASES)
        cases["readable"], cases["combine"][0]["in"] = [{"value": v, "for": "human", "out": True} for v in ({}, "allow")], [{}]
        cases["tighten"][0]["before"], cases["resync"][0]["derived_after"] = {"except": {}}, {}
        cases["propagate"][0]["after"], cases["session"][0]["lines"] = [{"R": DENY, "K": None}], [{"ai": {"all": "deny", "except": []}}]
        self.build("kbp")
        self.failing(6, *("%s: 値は" % t for t in ("readable 0", "readable 1", "combine 0", "tighten 0", "propagate 一段", "session 読んだ後", "resync 戻った")))

    def test_item6_cases_are_complete(self):  # C4
        self.data["kbp"]["visibility-cases.json"] = cases = copy.deepcopy(CASES)
        cases["combine"], cases["readable"][0]["out"] = [], 0
        del cases["tighten"]
        cases["session"][0]["own"] = {"all": "alow"}
        self.build("kbp")
        self.failing(6, "combine がないか、空", "tighten がないか、空", "readable 0: 答えが真偽値でない", "session 読んだ後: 値は")

    def test_item6_every_kind_of_case(self):  # IGK-4：送れない内容は届かない
        wrong = {"combine": ("out", ALLOW), "readable": ("out", True), "tighten": ("out", ALLOW),
                 "propagate": ("after", [{"R": DENY, "K": ALLOW}]), "session": ("out", ALLOW), "resync": ("keep", ALLOW),
                 "parse": ("text", '{"all":"deny"}')}  # 断るはずのものが読める
        for kind, (field, value) in wrong.items():
            self.data["kbp"]["visibility-cases.json"] = cases = copy.deepcopy(CASES)
            cases[kind][0][field] = value
            self.build("kbp")
            self.failing(6, kind)

    def test_item7_tag(self):
        write(self.root / "COMMON-CONTRACT.md", TEXT + "\n直した。\n")
        code, out = self.check()
        self.assertEqual(code, 1, out)
        self.assertIn("番号を上げ", out)
        self.assertIn("COMMON-CONTRACT.md", out)
        self.passing("--allow-untagged")
        write(self.root / "bundle.json", '{"bundle": "1.0-r2", "contract": "1.0"}\n')
        self.passing()


if __name__ == "__main__":
    unittest.main()
