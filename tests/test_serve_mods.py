"""模組翻譯的伺服器：介面與 AI 助理的整條流程（計畫 P4-U5 的 7.3）。"""

import json

import agents
import pytest
from build_maps import IDS, build
from build_mods import GEARS, WORDS, fake, jar, many, pack, write

from anvill10n.extract.mods import read_mods
from anvill10n.serve.service import Service
from anvill10n.serve.stdio import create_server
from anvill10n.translate import mods as projects
from anvill10n.translate.mods import ModProject
from anvill10n.workspace import lock, records, switching


def ui(root):
    return create_server(Service("ui", root, kind="mods"))


def agent(root, name=None):
    return create_server(Service("agent", root, name, kind="mods"))


def lots(folder):
    """有常用詞的模組：alpha 的名稱都有 Gear 或 Plate。"""
    names = {f"item.alpha.n{i}": f"{first} {second}" for i, (first, second) in enumerate((a, b) for b in ("Gear", "Plate") for a in WORDS[0])}
    beta = {f"item.beta.n{i}": f"{word} Gear" for i, word in enumerate(WORDS[0][:3])} | {"item.beta.only": "Beta Widget"}
    write(folder / "mods", alpha=jar("alpha", names | {"gui.alpha.hint": "Keep the Copper Gear dry, %s"}), beta=jar("beta", beta))
    return folder


async def bring(user, folder, **more) -> str:
    name = (await user.result("import_mods", paths=[str(folder)], version="1.20.1", **more))["workspace"]
    await user("select_workspace", name=name)
    return name


async def work(helper, limit=500) -> list[dict]:
    """照 Agent 的說明一直做到要停下來；回傳每一批。"""
    batches = []
    while len(batches) < limit:
        batch = await helper("next_batch", max_items=100)
        if not batch["items"]:
            return batches
        batches.append(batch)
        translations = [{"id": item["id"], "text": fake(item["text"])} for item in batch["items"]]
        answer = await helper("submit_translations", batch=batch["batch"], translations=translations)
        assert answer["rejected"] == []
    raise AssertionError("一直做不完")


def test_the_whole_way_from_folder_to_pack(tmp_path):
    folder = lots(tmp_path / "My Pack")

    async def scenario(user, helper):
        assert (await helper.error("progress")).startswith("請先在工具包的「模組翻譯」選一個專案")
        seen = await user.result("inspect_mods", paths=[str(folder)])
        versions = seen.pop("versions")
        assert (versions[0], versions[-1], len(versions)) == ("26.4.1", "1.17", 36)
        assert seen == {"version": None, "name": "My Pack", "jars": 2, "mods": 2, "missing": 29}
        name = await bring(user, folder)
        assert (await user("progress"))["counts"]["total"] == 0
        assert (await helper("next_batch"))["items"] == []

        # 先看會有幾筆、幾批，不改變任何東西；真的勾選之後，數字相同。
        seen = await user("choose_mods", ids=["alpha"], preview=True)
        assert (await user("progress"))["counts"]["total"] == 0
        chosen = await user("choose_mods", ids=["alpha"])
        assert chosen == seen == {"chosen": ["alpha"], "missing": 25, "new_terms": 2, "batches": 2}
        now = await user("progress")
        assert (now["stage"], now["names"], now["counts"]["total"], now["estimate"]) == ("names", {"total": 2, "confirmed": 0}, 25, 2)
        # 常用詞沒確認之前，不會發出其他文字。
        [terms] = await work(helper)
        assert [item["text"] for item in terms["items"]] == ["Plate", "Gear"]
        assert "出現 12 次，例如" in terms["items"][0]["where"] and "常用詞" in terms["notice"]
        waiting = await helper("next_batch")
        assert (waiting["stage"], waiting["items"]) == ("waiting_for_person", [])
        assert "常用詞" in waiting["message"]
        names = (await user("list_names"))["items"]
        await user("edit_text", id=next(n["id"] for n in names if n["source"] == "Gear"), translation="齒輪", base_version=next(n["version"] for n in names if n["source"] == "Gear"))
        assert (await user("confirm_names", all=True))["stage"] == "text"

        batches = await work(helper)
        items = [item for batch in batches for item in batch["items"]]
        assert len(items) == 25
        # 參考的譯名整批只附一次；每一筆只有編號、鍵與文字。
        assert {"source": "Gear", "target": "齒輪"} in batches[0]["names"]
        assert all(set(item) == {"id", "where", "text"} for item in items)
        assert next(item for item in items if item["text"].startswith("Keep"))["where"] == "gui.alpha.hint"
        assert (await user("progress"))["stage"] == "done"  # 譯文沒有照用常用詞也收

        target = tmp_path / "out.zip"
        result = await user.result("build_pack", path=str(target))
        assert result == {"path": str(target), "mods": 1, "entries": 25, "untranslated": 0}
        [snapshot] = (await user("list_snapshots"))["snapshots"]
        assert (snapshot["note"], snapshot["translated"]) == ("建立資源包", 27)
        [item] = (await user("list_workspaces"))["workspaces"]
        assert (item["name"], item["map_name"], item["form"], item["translated"], item["total"], item["selected"]) == (name, "My Pack", "mods", 25, 25, True)

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_only_what_is_new_is_sent_after_adding_a_mod(tmp_path):
    folder = lots(tmp_path / "Pack")
    beta = (folder / "mods/beta.jar").read_bytes()
    (folder / "mods/beta.jar").unlink()

    async def scenario(user, helper):
        name = await bring(user, folder)
        await user("choose_mods", all=True)
        await user("skip_terms")
        first = {item["id"] for batch in await work(helper) for item in batch["items"]}
        assert len(first) == 25
        issued = (tmp_path / "mods" / name / "l10n/progress.json").read_bytes()
        (folder / "mods/beta.jar").write_bytes(beta)
        source = await user("mods_source")
        assert (source["paths"], source["version"], source["outdated"]) == ([str(folder)], "1.20.1", True)
        result = await user.result("reload_mods")
        assert (result["added"], result["changed"], result["removed"]) == (4, 0, 0)
        # 重新讀取、建立資源包、匯出表格都不算「已發出」。
        await user.result("build_pack", path=str(tmp_path / "out.zip"))
        await user("export_table", path=str(tmp_path / "table.xlsx"))
        assert json.loads((tmp_path / "mods" / name / "l10n/progress.json").read_bytes())["issued"] == json.loads(issued)["issued"]

        await user("choose_mods", all=True)
        await user("skip_terms")
        second = [item for batch in await work(helper) for item in batch["items"]]
        assert [item["text"] for item in second] == ["Beta Widget"]  # 另外三個名稱沿用 alpha 的
        assert first.isdisjoint(item["id"] for item in second)

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_mods_that_are_not_chosen_are_never_sent(tmp_path):
    async def scenario(user, helper):
        await bring(user, pack(tmp_path / "Pack"))
        await user("choose_mods", ids=["gearbox"])
        sent = {item["text"] for batch in await work(helper) for item in batch["items"]}
        assert sent == set(GEARS.values())
        assert not any("Oil Can" in text or "Steel Bolt" in text or "Long Rope" in text for text in helper.seen)
        # 沒有勾選的不列；附了繁中卻還是英文的，選了才列。
        assert {item["text"] for item in (await user("list_texts"))["items"]} == sent
        assert (await user("list_texts", mod="lampworks"))["total"] == 0
        listed = await user("list_mods", query="LAMP")
        assert [(mod["id"], mod["chosen"], mod["translated"]) for mod in listed["items"]] == [("lampworks", False, 0)]

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_the_same_name_is_sent_once_and_can_be_split(tmp_path):
    parts = {f"item.{mod}.gear": "Copper Gear" for mod in "abc"}
    write(tmp_path / "mods", **{mod: jar(mod, {f"item.{mod}.gear": parts[f"item.{mod}.gear"]}) for mod in "abc"})

    async def scenario(user, helper):
        await bring(user, tmp_path / "mods")
        await user("choose_mods", all=True)
        [batch] = await work(helper)
        assert len(batch["items"]) == 1
        texts = (await user("list_texts", mod="b"))["items"]
        assert len(texts) == 1 and texts[0]["status"] == "translated"
        await user("set_status", ids=[texts[0]["id"]], action="separate")
        [alone] = (await user("list_texts", mod="b"))["items"]
        await user("edit_text", id=alone["id"], translation="銅製齒輪", base_version=alone["version"])
        seen = {item["where"].split("：")[0]: item["translation"] for item in (await user("list_texts"))["items"]}
        assert seen["B"] == "銅製齒輪" and seen["A"] == seen["C"] != "銅製齒輪"
        # 改沒有分開的，其他相同的一起改。
        [first] = (await user("list_texts", mod="a"))["items"]
        await user("edit_text", id=first["id"], translation="銅齒輪", base_version=first["version"])
        seen = {item["where"].split("：")[0]: item["translation"] for item in (await user("list_texts"))["items"]}
        assert seen == {"A": "銅齒輪", "B": "銅製齒輪", "C": "銅齒輪"}
        await user("set_status", ids=[alone["id"]], action="join")
        assert {item["translation"] for item in (await user("list_texts"))["items"]} == {"銅齒輪"}

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_a_batch_taken_before_the_english_changed_is_refused(tmp_path):
    folder = write(tmp_path / "mods", doors=jar("doors", {"gui.doors.a": "Open the red door", "gui.doors.b": "Knock twice"}))

    async def scenario(user, helper):
        await bring(user, folder)
        await user("choose_mods", all=True)
        old = await helper("next_batch")
        # 只是多了一個模組：手上的批次照收。
        write(folder, extra=jar("extra", {"gui.extra.a": "Something else"}))
        await user.result("reload_mods")
        [knock] = [item for item in old["items"] if item["text"] == "Knock twice"]
        answer = await helper("submit_translations", batch=old["batch"], translations=[{"id": knock["id"], "text": "敲兩下"}])
        assert answer["accepted"] == [knock["id"]]
        # 英文改了：再取過一次批，舊的也不能收。
        write(folder, doors=jar("doors", {"gui.doors.a": "Never open the blue door", "gui.doors.b": "Knock twice"}))
        await user.result("reload_mods")
        new = await helper("next_batch")
        [door] = [item for item in old["items"] if item["text"] == "Open the red door"]
        answer = await helper("submit_translations", batch=old["batch"], translations=[{"id": door["id"], "text": "打開紅色的門"}])
        assert answer["stale"] is True and "模組" in answer["message"]
        assert (await helper("submit_translations", batch=new["batch"], translations=[{"id": door["id"], "text": "絕對不要打開藍色的門"}]))["accepted"] == [door["id"]]

    agents.run(scenario, ui(tmp_path / "mods-root"), agent(tmp_path / "mods-root"))


@pytest.mark.parametrize("way", ["skip", "confirm"])
def test_settled_terms_do_not_come_back_by_themselves(tmp_path, way):
    write(tmp_path / "Pack/mods", **many(10, 100))

    async def scenario(user, helper):
        await bring(user, tmp_path / "Pack")
        assert (await user("choose_mods", all=True))["new_terms"] > 5
        if way == "skip":
            await user("skip_terms")
        else:
            await work(helper)
            await user("confirm_names", all=True)
        # 同樣的勾選、取消再勾回來、沒有改變的重新讀取，都不會再擋住其他文字。
        for ids in ({"all": True}, {"ids": []}, {"all": True}):
            assert (await user("choose_mods", **ids))["new_terms"] == 0
        assert (await user.result("reload_mods"))["new_terms"] == 0
        assert (await user("progress"))["stage"] == "text"
        # 新的模組帶來新的詞時才會再問。
        write(tmp_path / "Pack/mods", kites=jar("kites", {f"item.kites.k{n}": f"{word} Kite" for n, word in enumerate("Red Blue Green Amber Dusk Dawn".split())}))
        await user.result("reload_mods")
        assert (await user("choose_mods", all=True))["new_terms"] == 1
        assert [n["source"] for n in (await user("list_names"))["items"] if not n["confirmed"]] == ["Kite"]

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_the_estimate_matches_what_is_really_needed(tmp_path):
    write(tmp_path / "Pack/mods", **many(6, 120))

    async def scenario(user, helper):
        await bring(user, tmp_path / "Pack")
        batches = (await user("choose_mods", all=True))["batches"]
        assert batches == (await user("progress"))["estimate"] > 5
        done = len(await work(helper))
        await user("confirm_names", all=True)
        left = (await user("progress"))["estimate"]
        assert abs(left + done - batches) <= 1
        assert abs(len(await work(helper)) - left) <= 1
        assert (await user("progress"))["estimate"] == 0

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_restoring_brings_back_the_texts_and_the_choice(tmp_path):
    folder = pack(tmp_path / "Pack")

    async def scenario(user, helper):
        name = await bring(user, folder)
        await user("choose_mods", ids=["gearbox"])
        stale = await helper("next_batch")
        await work(helper)
        await user.result("build_pack", path=str(tmp_path / "out.zip"))
        before = records.load(tmp_path / "mods" / name)
        (folder / "mods/gearbox.jar").unlink()
        await user.result("reload_mods")
        await user("choose_mods", ids=[])
        [first] = (await user("list_snapshots"))["snapshots"]  # 內容相同時不重複存
        assert (await user.result("restore", id=first["id"]))["translated"] == 5
        assert records.load(tmp_path / "mods" / name) == before
        assert [mod["id"] for mod in projects.load_mods(tmp_path / "mods" / name)["mods"] if mod["chosen"]] == ["gearbox"]
        assert (await user("progress"))["unfinished_restore"] is None
        # 換回去的文字是照舊的模組，和現在的不同，要提醒重新讀取。
        assert (await user("mods_source"))["outdated"] is True
        # 還原之前發出去的批次作廢。
        answer = await helper("submit_translations", batch=stale["batch"], translations=[])
        assert answer["stale"] is True

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"))


def test_maps_and_mods_do_not_see_each_other(tmp_path):
    root = tmp_path / "both"

    async def scenario(maps, mods):
        await maps.result("import_map", path=str(build(IDS[2], tmp_path)), name="a-map")
        name = await bring(mods, pack(tmp_path / "Pack"))
        assert [w["name"] for w in (await maps("list_workspaces"))["workspaces"]] == ["a-map"]
        assert [w["name"] for w in (await mods("list_workspaces"))["workspaces"]] == [name]
        assert "不是地圖" in await maps.error("select_workspace", name=name)
        assert "不是模組翻譯的專案" in await mods.error("select_workspace", name="a-map")

    agents.run(scenario, agents.ui(root), ui(root))


def test_the_tools_of_each_mode(tmp_path):
    async def names(session):
        return [tool.name for tool in (await session.client.list_tools()).tools]

    async def scenario(user, helper, map_agent):
        assert await names(helper) == await names(map_agent)
        tools = await names(user)
        assert {"inspect_mods", "import_mods", "reload_mods", "list_mods", "choose_mods", "skip_terms", "build_pack", "restore"} < set(tools)
        assert {"import_map", "build", "check", "export", "add_styles"}.isdisjoint(tools)

    agents.run(scenario, ui(tmp_path / "mods"), agent(tmp_path / "mods"), agents.agent(tmp_path / "maps"))


@pytest.mark.parametrize("breaks", ["marker", "first", "last"])
def test_a_reload_that_is_cut_short(tmp_path, monkeypatch, breaks):
    """留下記號之前中斷等於沒有做過；之後中斷，下次開啟時接著做完。"""
    folder = pack(tmp_path / "Pack")
    path = projects.create(read_mods([folder]), [folder], tmp_path / "root", projects.release_named("1.20.1"))
    ModProject(path).choose(None, ["gearbox"])
    write(folder / "mods", extra=jar("extra", {"item.extra.a": "Extra Thing"}))
    before = {p: p.read_bytes() for p in sorted((path / "l10n").iterdir())}

    class Cut(BaseException):
        pass

    count = 0
    real = (switching.write_atomic, switching.rename)

    def rename(*arguments, **options):
        nonlocal count
        count += 1
        if breaks == "first" or (breaks == "last" and count == 6):
            raise Cut
        real[1](*arguments, **options)

    def mark(*arguments):
        if breaks == "marker":
            raise Cut
        real[0](*arguments)

    monkeypatch.setattr(switching, "rename", rename)
    monkeypatch.setattr(switching, "write_atomic", mark)
    with pytest.raises(Cut), lock(path):
        ModProject(path).reload(read_mods([folder]), [folder], projects.release_named("1.21.10"), None)
    monkeypatch.undo()
    if breaks == "marker":
        assert {p: p.read_bytes() for p in sorted((path / "l10n").iterdir())} == before
        with lock(path):
            ModProject(path).reload(read_mods([folder]), [folder], projects.release_named("1.21.10"), None)
    with lock(path):
        project = ModProject(path)
    assert "extra" in {mod["id"] for mod in project.mods}
    assert sum(r.status == records.PENDING for r in project.found) == 5
    assert project.workspace.joinpath("l10n/map.json").read_text(encoding="utf-8").count("1.21.10") == 1
    assert not (path / "switching.json").exists() and not (path / "switch.new").exists()
