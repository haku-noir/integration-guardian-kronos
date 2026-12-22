"""束の写しを作る（copy）、写しが原本と同じかを確かめる（verify）。使い方は README.md。"""
import argparse
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
MANIFEST = "copied.json"


class Stop(Exception):
    pass


def digest(data):
    """照合値。改行はLFにそろえて計算する。"""
    return hashlib.sha256(data.replace(b"\r\n", b"\n")).hexdigest()


def files(folder):
    """フォルダの中のファイルを {相対の名前: 中身} で返す。__pycache__ は見ない。"""
    found = {}
    for top, folders, names in os.walk(folder):
        folders[:] = [f for f in folders if f != "__pycache__"]
        for name in names:
            path = os.path.join(top, name)
            with open(path, "rb") as fh:
                found[os.path.relpath(path, folder).replace(os.sep, "/")] = fh.read()
    return found


def differences(expected, actual):
    """{名前: 照合値} どうしを比べ、(違いの種類, 名前) を返す。"""
    return ([("変わった", n) for n in sorted(set(expected) & set(actual)) if expected[n] != actual[n]]
            + [("足りない", n) for n in sorted(set(expected) - set(actual))]
            + [("余分", n) for n in sorted(set(actual) - set(expected))])


def checked(folder):
    """写しを copied.json と比べ、(番号, ファイル数, 違い) を返す。写しでなければ None。"""
    actual = files(folder)
    manifest = actual.pop(MANIFEST, None)
    if manifest is None:
        return None
    try:
        data = json.loads(manifest)
        number, expected = data["bundle"], dict(data["files"])
    except (ValueError, KeyError, TypeError):
        raise Stop("%s が読めません" % MANIFEST)
    return number, len(expected), differences(expected, {n: digest(b) for n, b in actual.items()})


def git(*args):
    done = subprocess.run(["git", "-C", HERE, "-c", "core.autocrlf=false", *args], capture_output=True)
    if done.returncode:
        raise Stop("git %s が失敗しました: %s" % (args[0], done.stderr.decode("utf-8", "replace").strip()))
    return done.stdout


def tagged(number):
    """タグ contracts-<番号> の、このフォルダの中身。タグがなければ None。"""
    tag = "refs/tags/contracts-" + number
    if not git("for-each-ref", tag):
        return None
    with tarfile.open(fileobj=io.BytesIO(git("archive", "--format=tar", tag))) as tar:
        return {m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}


def release(number):
    source = tagged(number)
    if source is None:
        raise Stop("タグがありません: contracts-" + number)
    if "bundle.py" not in source:
        raise Stop("contracts-%s には bundle.py がなく、写せません" % number)
    inside = json.loads(source["bundle.json"])["bundle"]
    if inside != number:
        raise Stop("タグ contracts-%s の中の番号が %s です。番号を上げてからタグを付けてください" % (number, inside))
    return source


def require_untouched(target):
    """置き換えてよいのは、手の入っていない写しと、空のフォルダだけ。"""
    if not os.path.exists(target):
        return
    if not os.path.isdir(target):
        raise Stop("写す先がフォルダではありません")
    found = checked(target)
    if found is None:
        if files(target):
            raise Stop("\n".join(["写しではないファイルがあるので、何も書きません"] + ["余分: " + n for n in sorted(files(target))]))
    elif found[2]:
        raise Stop("\n".join(["前の写しに手が入っているので、何も書きません"] + ["%s: %s" % d for d in found[2]]))


def copy(number, to):
    source, target = release(number), os.path.abspath(to)
    require_untouched(target)
    parent = os.path.dirname(target)
    os.makedirs(parent, exist_ok=True)
    work = tempfile.mkdtemp(prefix=".bundle-", dir=parent)
    try:
        new, old = os.path.join(work, "new"), os.path.join(work, "old")
        manifest = {"bundle": number, "files": {n: digest(source[n]) for n in sorted(source)}}
        text = json.dumps(manifest, ensure_ascii=False, indent=1) + "\n"
        for name, data in {**source, MANIFEST: text.encode("utf-8")}.items():
            path = os.path.join(new, *name.split("/"))
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as fh:
                fh.write(data)
        # 組み立て終えてから入れ替える。置けなければ、前の写しを戻す。
        previous = os.path.exists(target)
        if previous:
            os.rename(target, old)
        try:
            os.rename(new, target)
        except OSError:
            if previous:
                os.rename(old, target)
            raise
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print("写しました: %s（%d ファイル）" % (number, len(source)))


def verify():
    found = checked(HERE)
    if found is None:
        print("ここは写しではありません（%s がありません）" % MANIFEST)
        return 2
    number, count, bad = found
    for d in bad:
        print("%s: %s" % d)
    print("写し %s と違います" % number if bad else "写し %s のとおりです（%d ファイル）" % (number, count))
    return 1 if bad else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    make = commands.add_parser("copy", help="タグの中身から写しを作る")
    make.add_argument("--bundle", required=True, help="束の番号")
    make.add_argument("--to", required=True, help="写す先のフォルダ")
    commands.add_parser("verify", help="この写しが原本と同じかを確かめる")
    args = parser.parse_args()
    try:
        if args.command == "verify":
            return verify()
        copy(args.bundle, args.to)
        return 0
    except (Stop, OSError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
