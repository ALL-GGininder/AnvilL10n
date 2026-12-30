"""CI 與發佈流程的核對（tools/release_check.py）。在暫存的 repo 裡改錯一處，確認擋得下來。"""

import hashlib
import json
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))

import release_check as check  # noqa: E402

FILES = [
    "toolkit/package.json", "toolkit/package-lock.json", "toolkit/Cargo.toml", "toolkit/Cargo.lock", "toolkit/讀我.txt",
    "toolkit/component.lock.json", "src/anvill10n/__init__.py", "requirements.lock", "pyproject.toml", "LICENSE", "tools/component.spec",
]  # fmt: skip


def git(repo: Path, *arguments: str) -> str:
    identity = ("-c", "user.name=test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false")
    return subprocess.run(["git", "-C", repo, *identity, *arguments], check=True, capture_output=True, encoding="utf-8").stdout.strip()


def commit(repo: Path) -> str:
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "--allow-empty", "-m", "test")
    return git(repo, "rev-parse", "HEAD")


def edit(repo: Path, name: str, old: str, new: str) -> None:
    text = (repo / name).read_text(encoding="utf-8")
    assert old in text
    (repo / name).write_text(text.replace(old, new, 1), encoding="utf-8", newline="\n")


def set_version(repo: Path, new: str) -> None:
    """像真的改版本號：只改主程式自己的，不動版本剛好相同的套件。"""
    old = check.app_version(repo)
    for name, count in (("package.json", 1), ("package-lock.json", 2), ("Cargo.toml", 1), ("讀我.txt", 2)):
        path = repo / "toolkit" / name
        path.write_text(path.read_text(encoding="utf-8").replace(old, new, count), encoding="utf-8", newline="\n")
    path = repo / "toolkit/Cargo.lock"
    crates = path.read_text(encoding="utf-8").split("[[package]]")
    path.write_text("[[package]]".join(c if "source = " in c else c.replace(old, new) for c in crates), encoding="utf-8", newline="\n")
    guide = repo / "toolkit/讀我.txt"
    text = guide.read_text(encoding="utf-8").replace(check.TEST_VERSION, "")
    guide.write_text(text + check.TEST_VERSION * check.is_test(new), encoding="utf-8", newline="\n")


@pytest.fixture
def repo(tmp_path) -> Path:
    """可以發佈正式版的樣子：文件也改好了。原始碼現在是測試版時，用它之後的正式版。"""
    root = tmp_path / "repo"
    for name in FILES:
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / name, root / name)
    set_version(root, check.app_version(root).partition("-")[0])
    app, component = check.app_version(root), check.component_lock(root)["version"]
    # 準備下一版元件時，原始碼會比 lock 新；測試從兩邊相同開始
    edit(root, "src/anvill10n/__init__.py", f'"{check.component_version(root)}"', f'"{component}"')
    page = f"{check.RELEASES}/tag/v{app} AnvilKit-{app}-windows-x64.zip {check.RELEASES}/tag/component-v{component} acceptance/v{app}.md\n"
    for name in ("README.md", "docs/usage.md", "docs/guide/伺服器.md", f"docs/acceptance/v{app}.md"):
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        (root / name).write_text(page, encoding="utf-8")
    git(tmp_path, "init", "-q", "repo")
    commit(root)
    return root


def problems(function, *arguments) -> str:
    with pytest.raises(check.Problems) as caught:
        function(*arguments)
    return "\n".join(caught.value.args)


def test_this_repo_has_one_version():
    check.versions(ROOT)


@pytest.mark.parametrize("name", ["toolkit/package.json", "toolkit/package-lock.json", "toolkit/Cargo.toml", "toolkit/Cargo.lock", "toolkit/讀我.txt"])
def test_one_forgotten_version_is_found(repo, name):
    version = check.app_version(repo)
    edit(repo, name, version, "99.0.0")
    assert "99.0.0" in problems(check.versions, repo)


def test_the_guide_and_the_lock_point_at_the_same_component(repo):
    version = check.component_lock(repo)["version"]
    edit(repo, "toolkit/讀我.txt", f"component-v{version}", "component-v0.0.1")
    edit(repo, "toolkit/component.lock.json", f"component-v{version}/", "v1.0.0/")
    found = problems(check.versions, repo)
    assert "讀我.txt" in found and "component.lock.json 的 url" in found


def test_a_changed_component_needs_a_new_version(repo):
    version = check.component_version(repo)
    check.bumped(repo)  # 還沒發佈
    git(repo, "tag", f"component-v{version}")
    check.bumped(repo)

    edit(repo, "requirements.lock", "pytest==", "pytest==0.")  # 只有測試用到
    check.bumped(repo)
    edit(repo, "requirements.lock", "pillow==", "pillow==0.")
    assert "pillow" in problems(check.bumped, repo)

    (repo / "src/anvill10n/新增.py").write_text("", encoding="utf-8")
    commit(repo)
    assert "src/anvill10n/新增.py" in problems(check.bumped, repo)
    edit(repo, "src/anvill10n/__init__.py", version, "99.0.0")
    check.bumped(repo)


def test_ready_to_release(repo):
    app = check.app_version(repo)
    check.ready(repo, "app", app)
    check.ready(repo, "component", check.component_version(repo))
    assert "99.0.0" in problems(check.ready, repo, "app", "99.0.0")

    git(repo, "tag", f"v{app}")
    assert "已經發佈過" in problems(check.ready, repo, "app", app)


def test_not_ready_until_the_documents_are_changed(repo):
    app = check.app_version(repo)
    edit(repo, "README.md", f"tag/v{app}", "tag/v0.0.1")
    edit(repo, "docs/usage.md", "\n", "\n這一版還沒發佈\n")
    edit(repo, "docs/guide/伺服器.md", f"acceptance/v{app}", "acceptance/v0.0.1")
    edit(repo, "docs/guide/伺服器.md", "\n", "\n這一版還沒發佈\n")
    (repo / f"docs/acceptance/v{app}.md").unlink()
    edit(repo, "src/anvill10n/__init__.py", check.component_version(repo), "99.0.0")
    found = problems(check.ready, repo, "app", app)
    for expected in ("README.md 第 1 行", "docs/usage.md 還寫著", "docs/guide/伺服器.md 第 1 行", "docs/guide/伺服器.md 還寫著", "沒有測試紀錄", "先發佈元件"):
        assert expected in found


def test_the_component_must_be_the_one_in_the_lock(repo, monkeypatch):
    name = check.ZIP["component"].format(check.component_lock(repo)["version"])
    (repo / "dist").mkdir()
    (repo / "dist" / name).write_bytes(b"other")
    assert "和 component.lock.json 不同" in problems(check.fetch, repo, repo / "dist")

    def missing(*_, **__):
        raise OSError("404")

    monkeypatch.setattr(check.urllib.request, "urlopen", missing)
    assert "先發佈元件" in problems(check.fetch, repo, repo / "empty")


def packed(repo: Path, folder: Path, kind: str) -> dict:
    """像流程一樣放進草稿：檔案、說明和 GitHub 的回答。"""
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()
    version = {"app": check.app_version, "component": check.component_version}[kind](repo)
    path = folder / check.ZIP[kind].format(version)
    with zipfile.ZipFile(path, "w") as file:
        if kind == "app":
            file.writestr("AnvilKit/讀我.txt", f"\ufeffAnvilKit {version}\r\n")
            file.writestr("AnvilKit/anvilkit.exe", check.component_lock(repo)["sha256"])
        else:
            file.writestr("component.json", json.dumps({"version": version}))
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    (folder / check.SUMS).write_text(f"{digest}  {path.name}\n", encoding="utf-8", newline="\n")
    body = check.notes(repo, kind, folder, ROOT / ".github/release")
    assert "{{" not in body and digest in body and path.name in body
    return {"draft": True, "tag_name": check.TAG[kind].format(version), "target_commitish": git(repo, "rev-parse", "HEAD"), "body": body,
            "prerelease": check.is_test(version)}  # fmt: skip


@pytest.mark.parametrize("kind", ["app", "component"])
def test_a_draft_is_published_only_when_everything_matches(repo, tmp_path, kind):
    folder = tmp_path / "files"
    release = packed(repo, folder, kind)
    assert "沒有寫" in problems(check.draft, repo, kind, release, folder)
    release["body"] = re.sub(r"（待填.*?）", "寫好了", release["body"])
    check.draft(repo, kind, release, folder)

    for change, expected in (
        ({"draft": False}, "已經公開"), ({"prerelease": True}, "不能標成 Pre-release"), ({"tag_name": "v0.0.1"}, "tag 是 v0.0.1"),
        ({"target_commitish": "main"}, "不是完整的 commit"), ({"body": "寫好了"}, "沒有這個檔案的 SHA-256"),
    ):  # fmt: skip
        assert expected in problems(check.draft, repo, kind, release | change, folder)

    archive = next(folder.glob("*.zip"))
    archive.write_bytes(archive.read_bytes() + b"\0")
    assert "不符" in problems(check.draft, repo, kind, release, folder)
    archive.unlink()
    assert "草稿的檔案應該是" in problems(check.draft, repo, kind, release, folder)


def test_a_draft_built_from_another_commit_is_refused(repo, tmp_path):
    folder = tmp_path / "files"
    release = packed(repo, folder, "app")
    release["body"] = re.sub(r"（待填.*?）", "寫好了", release["body"])
    git(repo, "tag", release["tag_name"])
    commit(repo)
    found = problems(check.draft, repo, "app", release, folder)
    assert "不是完整的 commit" in found and "已經指到別的 commit" in found


def test_the_program_must_carry_the_current_component(repo, tmp_path):
    folder = tmp_path / "files"
    release = packed(repo, folder, "app")
    edit(repo, "toolkit/component.lock.json", check.component_lock(repo)["sha256"], "0" * 64)
    assert "裝不了元件" in problems(check.draft, repo, "app", release, folder)


def test_a_fix_for_an_old_version_is_not_the_latest(repo):
    for tag in ("v3.0.2", "v4.0.0", "v3.9.10", "component-v9.0.0", "m14"):
        git(repo, "tag", tag)
    assert not check.latest(repo, "3.0.3")
    assert check.latest(repo, "4.0.0") and check.latest(repo, "4.0.1") and check.latest(repo, "10.0.0")


@pytest.fixture
def trial(repo) -> Path:
    """4.0.0-rc.1 的樣子：README 和使用說明還是上一個正式版的。"""
    set_version(repo, f"{check.app_version(repo)}-rc.1")
    for name in ("README.md", "docs/usage.md"):
        (repo / name).write_text(f"{check.RELEASES}/tag/v0.0.1 新功能還沒發佈\n", encoding="utf-8")
    commit(repo)
    return repo


def test_a_test_version_leaves_the_documents_alone(trial):
    app = check.app_version(trial)
    final = app.partition("-")[0]
    check.versions(trial)
    check.ready(trial, "app", app)
    assert "原始碼是" in problems(check.ready, trial, "app", final)

    record = trial / f"docs/acceptance/v{final}.md"
    record.rename(record.with_name("other.md"))
    edit(trial, "toolkit/讀我.txt", check.TEST_VERSION, "")
    git(trial, "tag", f"v{final}")
    found = problems(check.ready, trial, "app", app)
    for expected in (f"沒有測試紀錄 docs/acceptance/v{final}.md", "沒有寫這是測試版", f"正式版 {final} 已經發佈過"):
        assert expected in found


def test_a_final_version_must_not_say_it_is_a_test(repo):
    edit(repo, "toolkit/讀我.txt", "\n", "\n這是測試版\n")
    assert "還寫著這是測試版" in problems(check.ready, repo, "app", check.app_version(repo))


@pytest.mark.parametrize("wrong", ["4.0.0-rc", "4.0.0-rc.0", "4.0.0-beta.1", "4.0.0-rc.1.2", "4.0"])
def test_only_one_way_to_write_a_test_version(repo, wrong):
    set_version(repo, wrong)
    assert "-rc.1" in problems(check.versions, repo)


def test_a_test_version_is_published_as_a_prerelease(trial, tmp_path):
    folder = tmp_path / "files"
    release = packed(trial, folder, "app")
    final = check.app_version(trial).partition("-")[0]
    assert f"這是 {final} 的測試版" in release["body"] and f"docs/acceptance/v{final}.md" in release["body"]
    release["body"] = re.sub(r"（待填.*?）", "寫好了", release["body"])
    check.draft(trial, "app", release, folder)
    assert "要標成 Pre-release" in problems(check.draft, trial, "app", release | {"prerelease": False}, folder)


def test_a_test_version_is_never_the_latest(repo):
    for tag in ("v3.0.2", "v4.0.0-rc.1"):
        git(repo, "tag", tag)
    assert not check.latest(repo, "4.0.0-rc.2") and not check.latest(repo, "5.0.0-rc.1")
    assert check.latest(repo, "3.0.3") and check.latest(repo, "4.0.0")
