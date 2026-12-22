"""束の写しの道具（contracts/bundle.py）の試験。一時フォルダの小さなGitリポジトリで行う。"""
import contextlib
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

CONTRACTS = Path(__file__).resolve().parents[1] / "contracts"
GIT_ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
           **{"GIT_%s_%s" % (who, what): "test" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")}}


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, env=GIT_ENV)


def python(script, *args, env=None):
    done = subprocess.run([sys.executable, "-I", "-B", "-X", "utf8", str(script), *args],
                          capture_output=True, encoding="utf-8", env=env)
    return done.returncode, done.stdout + done.stderr


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))


def link(target, at):
    """フォルダへのリンク。作る権利のないWindowsでは、ジャンクションにする。"""
    try:
        os.symlink(target, at, target_is_directory=True)
    except OSError:
        import _winapi
        _winapi.CreateJunction(str(target), str(at))


class BundleTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.repo, self.copy = Path(temp.name, "origin"), Path(temp.name, "product", "contracts")
        self.origin = self.repo / "contracts"
        self.origin.mkdir(parents=True)
        self.copy.parent.mkdir()
        git(self.repo, "init", "-q")
        shutil.copy(CONTRACTS / "bundle.py", self.origin / "bundle.py")
        write(self.origin / "text.md", "一行目\n二行目\n")
        write(self.origin / "sub" / "old.json", '{"a": 1}\n')
        self.release("1.0-r1")

    def release(self, number):
        write(self.origin / "bundle.json", json.dumps({"bundle": number, "contract": "1.0"}) + "\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", number)
        git(self.repo, "tag", "contracts-" + number)

    def make_copy(self, number="1.0-r1"):
        return python(self.origin / "bundle.py", "copy", "--bundle", number, "--to", str(self.copy))

    def verify(self, **options):
        return python(self.copy / "bundle.py", "verify", **options)

    def snapshot(self, folder):
        return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}

    def test_copy_then_verify_without_git(self):
        self.assertEqual(self.make_copy()[0], 0)
        manifest = json.loads((self.copy / "copied.json").read_text("utf-8"))
        self.assertEqual(manifest["bundle"], "1.0-r1")
        self.assertEqual(set(manifest["files"]), {"bundle.json", "bundle.py", "text.md", "sub/old.json"})
        code, out = self.verify(env={**os.environ, "PATH": ""})
        self.assertEqual(code, 0, out)

    def test_verify_finds_changed_missing_and_extra(self):
        self.make_copy()
        write(self.copy / "text.md", "一行目\n二行め\n")
        (self.copy / "sub" / "old.json").unlink()
        write(self.copy / "added.txt", "x")
        code, out = self.verify()
        self.assertEqual(code, 1, out)
        for line in ("変わった: text.md", "足りない: sub/old.json", "余分: added.txt"):
            self.assertIn(line, out)

    def test_verify_ignores_crlf_and_pycache(self):
        self.make_copy()
        write(self.copy / "text.md", "一行目\r\n二行目\r\n")
        write(self.copy / "sub" / "__pycache__" / "x.pyc", "x")
        code, out = self.verify()
        self.assertEqual(code, 0, out)

    def test_verify_on_origin_is_not_a_copy(self):
        code, out = python(self.origin / "bundle.py", "verify")
        self.assertEqual(code, 2, out)
        self.assertIn("写しではありません", out)

    def test_working_changes_are_not_copied(self):
        write(self.origin / "text.md", "作業中\n")
        write(self.origin / "untracked.md", "作業中\n")
        self.assertEqual(self.make_copy()[0], 0)
        self.assertEqual((self.copy / "text.md").read_text("utf-8"), "一行目\n二行目\n")
        self.assertFalse((self.copy / "untracked.md").exists())

    def test_new_bundle_replaces_old_files(self):
        self.make_copy()
        (self.origin / "sub" / "old.json").unlink()
        write(self.origin / "new.json", "{}\n")
        self.release("1.0-r2")
        code, out = self.make_copy("1.0-r2")
        self.assertEqual(code, 0, out)
        self.assertFalse((self.copy / "sub").exists())
        self.assertTrue((self.copy / "new.json").exists())
        self.assertEqual(os.listdir(self.copy.parent), ["contracts"])

    def test_touched_copy_is_not_overwritten(self):
        for name, content in (("text.md", "手直し\n"), ("memo.md", "メモ\n")):
            shutil.rmtree(self.copy, ignore_errors=True)
            self.make_copy()
            write(self.copy / name, content)
            before = self.snapshot(self.copy)
            code, out = self.make_copy()
            self.assertEqual(code, 1, out)
            self.assertIn(name, out)
            self.assertEqual(self.snapshot(self.copy), before)

    def test_folder_that_is_not_a_copy_is_left_alone(self):
        write(self.copy / "mine.txt", "x")
        code, out = self.make_copy()
        self.assertEqual(code, 1, out)
        self.assertIn("mine.txt", out)
        self.assertEqual(self.snapshot(self.copy), {"mine.txt": b"x"})

    def test_failed_swap_keeps_previous_copy(self):
        self.make_copy()
        before = self.snapshot(self.copy)
        module, rename, calls = self.load(), os.rename, []

        def fail_on_second(source, target):
            calls.append(target)
            if len(calls) == 2:  # 前の写しをよけた後、新しい写しを置くところ
                raise OSError("置けない")
            rename(source, target)

        exists = os.path.exists
        unsure = mock.patch.object(os.path, "exists", lambda p: not str(p).endswith("old") and exists(p))  # 存在の確認に頼らない
        with mock.patch.object(os, "rename", fail_on_second), unsure, self.assertRaises(OSError):
            module.copy("1.0-r1", str(self.copy))
        self.assertEqual(self.snapshot(self.copy), before)
        self.assertEqual(os.listdir(self.copy.parent), ["contracts"])

    def load(self):
        spec = importlib.util.spec_from_file_location("bundle_under_test", self.origin / "bundle.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def stopped_copy(self, rename):
        """os.rename を差し替えて写し、止まった理由を返す。"""
        module = self.load()
        with mock.patch.object(os, "rename", rename), self.assertRaises(module.Stop) as stopped:
            module.copy("1.0-r1", str(self.copy))
        return str(stopped.exception)

    def test_copy_set_aside_is_kept_until_it_is_settled(self):  # B1
        self.make_copy()
        module, before, rename = self.load(), self.snapshot(self.copy), os.rename
        for error in (OSError, KeyboardInterrupt):  # 戻すところで失敗しても、途中で止められても
            def only_set_aside(source, target):
                if Path(source) != self.copy:
                    raise error("置けない")
                rename(source, target)

            shown = io.StringIO()
            with mock.patch.object(os, "rename", only_set_aside), contextlib.redirect_stderr(shown), self.assertRaises(error):
                module.copy("1.0-r1", str(self.copy))
            kept = Path(shown.getvalue().splitlines()[-1])
            self.assertEqual(self.snapshot(kept), before)
            rename(kept, self.copy)
            shutil.rmtree(kept.parent)
        with mock.patch.object(os, "rename", side_effect=PermissionError("使用中")), self.assertRaises(PermissionError):
            module.copy("1.0-r1", str(self.copy))  # よけられなければ、何も残さない
        self.assertEqual(os.listdir(self.copy.parent), ["contracts"])

    def test_only_compiled_files_in_caches_are_replaced(self):
        for name in ("sub/__pycache__/memo.txt", "__pycache__/linked"):
            self.make_copy()
            if name.endswith("linked"):
                (self.copy / "__pycache__").mkdir()
                link(self.origin, self.copy / name)
            else:
                write(self.copy / name, "x")
            code, out = self.make_copy()
            self.assertEqual(code, 1, out)
            self.assertIn("余分: " + name, out)
            self.assertTrue(os.path.lexists(self.copy / name))
            shutil.rmtree(self.copy)
        self.make_copy()
        write(self.copy / "__pycache__" / "x.pyc", "x")
        code, out = self.make_copy()
        self.assertEqual(code, 0, out)

    def test_destination_that_is_a_link_stops(self):
        self.make_copy()
        real = self.copy.with_name("real")
        os.rename(self.copy, real)
        link(real, self.copy)
        before = self.snapshot(real)
        code, out = self.make_copy()
        self.assertEqual(code, 1, out)
        self.assertIn("リンク", out)
        self.assertEqual(self.snapshot(real), before)
        self.assertEqual(sorted(os.listdir(self.copy.parent)), ["contracts", "real"])

    def test_file_added_after_the_check_is_not_lost(self):  # B2
        self.make_copy()
        rename = os.rename

        def add_then_rename(source, target):
            if Path(source) == self.copy:
                write(self.copy / "late.txt", "x")
            rename(source, target)

        self.assertIn("late.txt", self.stopped_copy(add_then_rename))
        self.assertTrue((self.copy / "late.txt").exists())
        self.assertEqual(os.listdir(self.copy.parent), ["contracts"])

    def test_caches_links_and_unreadable_folders_count(self):  # B3
        write(self.copy / "__pycache__" / "x.pyc", "x")
        code, out = self.make_copy()
        self.assertEqual(code, 1, out)
        self.assertIn("__pycache__/x.pyc", out)
        shutil.rmtree(self.copy)
        self.make_copy()
        link(self.origin, self.copy / "linked")
        code, out = self.verify()
        self.assertEqual(code, 1, out)
        self.assertIn("余分: linked\n", out)
        module, scandir = self.load(), os.scandir

        def deny(path):
            if Path(path).name == "sub":
                raise PermissionError("読めない")
            return scandir(path)

        with mock.patch.object(os, "scandir", deny), self.assertRaises(PermissionError):
            module.files(str(self.copy))

    def test_archive_that_drops_files_stops(self):  # B4
        write(self.repo / ".git" / "info" / "attributes", "contracts/text.md export-ignore\n")
        code, out = self.make_copy()
        self.assertEqual(code, 1, out)
        self.assertIn("text.md", out)
        self.assertFalse(self.copy.exists())

    def test_built_copy_and_its_number_are_checked(self):  # B5、B6
        module = self.load()

        def damaged(path, mode="r"):
            handle = open(path, mode)
            if mode == "wb" and path.endswith("text.md"):
                handle.write(b"x")
            return handle

        with mock.patch.object(module, "open", damaged, create=True), self.assertRaises(module.Stop):
            module.copy("1.0-r1", str(self.copy))
        self.assertFalse(self.copy.exists())
        self.make_copy()
        manifest = json.loads((self.copy / "copied.json").read_text("utf-8"))
        write(self.copy / "copied.json", json.dumps({**manifest, "bundle": "1.0-r9"}))
        code, out = self.verify()
        self.assertEqual(code, 1, out)
        self.assertIn("番号が違う", out)
        write(self.origin / "copied.json", "{}\n")
        self.release("1.0-r2")
        shutil.rmtree(self.copy)
        code, out = self.make_copy("1.0-r2")
        self.assertEqual(code, 1, out)
        self.assertIn("copied.json", out)

    def test_bundles_that_cannot_be_copied(self):
        git(self.repo, "rm", "-q", "--cached", "contracts/bundle.py")
        write(self.origin / "bundle.json", '{"bundle": "1.0-r2", "contract": "1.0"}\n')
        git(self.repo, "commit", "-q", "-a", "-m", "bundle.py のない束")
        git(self.repo, "tag", "contracts-1.0-r2")
        self.release("1.0-r4")
        git(self.repo, "tag", "contracts-1.0-r3")  # 番号を上げ忘れた束
        for number, reason in (("1.0-r2", "bundle.py がなく"), ("1.0-r3", "番号が 1.0-r4"), ("1.0-r9", "タグがありません")):
            code, out = self.make_copy(number)
            self.assertEqual(code, 1, out)
            self.assertIn(reason, out)
            self.assertFalse(self.copy.exists())


if __name__ == "__main__":
    unittest.main()
