// 資料包（每個世界各自一份）與伺服器資源包（整個伺服器共用一個網址）。
import {
  type CheckedPack, type DataPack, type PackAct, type ServerPacks, type ServerRefusal, addPack, backupServer, cancelServer, checkResourcePack, forgetPack, packLater, pickPath, removePack, saveServerSettings, serverPacks, serverSettings, setResourcePack,
} from "../../api";
import * as kit from "../../kit";
import { working } from "../shared/unsaved";
import { backUpRunning, confirm, failed, job } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf } from "./words";

/** 已經是文字元件（JSON）的不用再包一層。只看開頭會把「[活動] …」也當成 JSON。 */
function isComponent(text: string): boolean {
  try {
    const value: unknown = JSON.parse(text);
    return typeof value === "string" || (typeof value === "object" && value !== null);
  } catch { return false; }
}

/** 存檔時包成 `{"text":…}` 的，拆開變回使用者打的字。拆開後又像文字元件的照原樣，再存一次才不會變。 */
function plain(saved: string): string {
  try {
    const value: unknown = JSON.parse(saved);
    if (typeof value !== "object" || value === null || Object.keys(value).join() !== "text") return saved;
    const { text } = value as { text: unknown };
    return typeof text === "string" && !isComponent(text) ? text : saved;
  } catch { return saved; }
}

export function packsSection(context: Context): Section {
  const { id, live } = context;
  const note = kit.text("", "soft", { wrap: true });
  const list = kit.stack();
  const resource = kit.stack();
  let data: ServerPacks | null = null;
  /** 啟用中的，照載入的順序；`null` 是看不出來。 */
  let enabled: string[] | null = null;

  const kept = () => context.card().condition === "kept";
  const ready = () => kept() && live.status?.state === "running";
  const act = async (next: PackAct) => {
    try {
      if (ready()) await live.ask((ask) => ({ do: "pack", id: ask, act: next }));
      else {
        await packLater(id, next);
        kit.toast("記下來了", "下次啟動後套用");
      }
      return true;
    } catch (error) {
      failed("沒有改變", error);
      return false;
    } finally { await load(); }
  };

  const row = (pack: DataPack): HTMLElement => {
    const own = `file/${pack.name}`;
    const at = enabled?.indexOf(own) ?? -1;
    // 停止時剛加入的：遊戲下次啟動時會自己啟用。
    const fresh = context.card().condition === "stopped" && enabled !== null && at < 0 && !data!.disabled?.includes(own);
    const on = enabled === null ? null : at >= 0 || fresh;
    const waiting = data!.pending.find((next) => next.name === pack.name);
    const state = pack.problem ? kit.text("不能使用", "error") : waiting ? kit.text(`下次啟動後${{ enable: "啟用", disable: "停用", move: "調整順序" }[waiting.pack]}`, "warning") : on === null ? kit.text("還不知道有沒有啟用", "muted") : fresh ? kit.text("下次啟動時會啟用", "warning") : on ? kit.text("啟用中", "done") : kit.text("停用", "muted");
    const files = (enabled ?? []).filter((name) => name.startsWith("file/"));
    const place = files.indexOf(own);
    const usable = !pack.problem && (ready() || context.card().condition === "stopped");
    return kit.stack(
      kit.row(kit.text(pack.name, "normal", { wrap: true }), state, kit.spacer(),
        ...(on && place > 0 ? [kit.button("往前", () => { const all = enabled!; const before = all.indexOf(files[place - 1]); return act({ pack: "move", name: pack.name, after: all[before - 1] ?? null }); }, { disabled: !usable })] : []),
        ...(on && place >= 0 && place < files.length - 1 ? [kit.button("往後", () => act({ pack: "move", name: pack.name, after: files[place + 1] }), { disabled: !usable })] : []),
        ...(waiting ? [kit.button("不要了", async () => {
          await forgetPack(id, waiting).catch((error) => failed("沒有取消", error));
          await load();
        })] : []),
        kit.button(on ? "停用" : "啟用", () => act({ pack: on ? "disable" : "enable", name: pack.name }), { disabled: !usable }),
        kit.button("移除", () => confirm(`移除「${pack.name}」？`, ["會移到資源回收筒。", "它加的方塊、物品和機關可能不能用。", ...(pack.terrain ? ["它有世界生成的內容，移除之後世界可能打不開。建議先備份。"] : [])], "移除", async () => {
          // 執行中要先停用；停用不了就不移除。問的時候可能剛在遊戲裡啟用，要看現在的。
          if (ready() && enabled?.includes(own) && !(await act({ pack: "disable", name: pack.name }))) return;
          await removePack(id, pack.name).catch((error) => failed("沒有移除", error));
          await load();
        }))),
      ...(pack.problem ? [kit.text(pack.problem, "error", { wrap: true })] : [kit.text(pack.about || "沒有說明", "muted", { wrap: true })]),
      ...(pack.fits === false ? [kit.text("它說自己不支援這個遊戲版本，可能會出錯。", "warning", { wrap: true })] : []),
      ...(pack.terrain ? [kit.text("有世界生成的內容：重新啟動後才生效，已經產生的地形不會改變。", "muted", { wrap: true })] : []));
  };
  const draw = () => {
    if (!data) return;
    kit.setText(note, `世界「${data.world}」的資料包。後面的會蓋掉前面的。遊戲內建的不會列在這裡。`);
    list.replaceChildren(...(data.packs.length ? data.packs.map(row) : [kit.text("還沒有資料包", "muted")]));
  };

  const add = async (kind: "folder" | "open") => {
    const path = await pickPath(kind === "folder" ? { kind, title: "選擇資料包的資料夾" } : { kind, title: "選擇資料包（zip）", extensions: ["zip"] }).catch(() => null);
    if (path === null || context.left()) return;
    let first = true;
    const box = kit.dialog({
      title: "加入資料包",
      body: [kit.text(path, "soft", { wrap: true }), kit.message("info", "會複製一份，原來的檔案不會改變。"), kit.checkbox("先備份世界", first, (next) => { first = next; }),
        ...(kept() ? [kit.text("伺服器執行中，加入後會重新載入，可能會頓一下。", "soft", { wrap: true })] : [])],
      actions: [kit.button("取消", () => box.close()), kit.button("加入", async () => {
        box.close();
        // 備份沒有成功就不加入。
        const running = kept();
        if (first && !running && !(await job("備份", (progress) => backupServer(id, progress)))) return;
        await put(path, first && running);
      }, { tone: "primary" })],
    });
  };
  /** 執行中的先備份，再複製進來並啟用。途中關閉視窗會先問。 */
  const put = async (path: string, backUpFirst: boolean) => {
    const name = context.card().name;
    let [copying, dropped, bad] = [false, false, false];
    const end = working("加入資料包", () => {
      dropped = true;
      if (copying) void cancelServer();
      else live.ask((ask) => ({ do: "cancel_backup", id: ask })).catch(() => {});
    });
    try {
      if (backUpFirst && !(await backUp(() => dropped))) {
        bad = !dropped;
        return;
      }
      if (dropped) return;
      // 備份的時候離開了，就不要再改這個伺服器。
      if (context.left()) return kit.toast("沒有加入資料包", `已經離開「${name}」`);
      copying = true;
      const pack = await addPack(id, path);
      if (dropped) return;
      if (context.left() && ready()) return kit.toast("資料包加入了，還沒有啟用", `可以到「${name}」的這一頁啟用`);
      await load();
      if (ready() && !(await act({ pack: "enable", name: pack.name }))) {
        bad = true;
        return;
      }
      kit.toast("加入好了", pack.terrain ? "重新啟動後才會生效" : pack.name);
    } catch (error) {
      bad = (error as ServerRefusal).kind !== "cancelled";
      if (bad) failed("沒有加入", error);
    } finally { end(bad); }
  };
  /** 備份執行中的伺服器。`dropped` 回答是不是自己取消了，那就不用說明。 */
  const backUp = async (dropped: () => boolean): Promise<boolean> => {
    const done = kit.toastUntil("正在備份…");
    try {
      await backUpRunning(context);
      return true;
    } catch (error) {
      // 離開之後連線就關了，由呼叫的一方說明。
      if (context.left()) return true;
      if (!dropped()) failed("沒有備份好，所以沒有加入資料包", error);
      return false;
    } finally { done(); }
  };

  // ---------- 資源包 ----------
  /** 正在檢查網址。 */
  let checking = false;
  /** 填了還沒有使用的網址，或正在打詢問的文字；這時重讀會把打好的和檢查的結果清掉。 */
  let editing = () => false;
  const drawResource = async () => {
    editing = () => false;
    const settings = await serverSettings(id).catch((error) => void resource.replaceChildren(kit.message("error", reasonOf(error))));
    if (!settings) return;
    const { values } = settings;
    const now = values["resource-pack"] ?? "";
    let url = now;
    let checked: CheckedPack | null = null;
    editing = () => checking || url !== now || document.activeElement === words.input;
    const result = kit.stack();
    const use = kit.button("使用這個資源包", async () => {
      try {
        await setResourcePack(id, { url: url.trim(), checked: checked! });
        kit.toast("設定好了", "重新啟動伺服器後生效");
        await drawResource();
      } catch (error) { failed("沒有存檔", error); }
    }, { tone: "primary", disabled: true });
    const field = kit.textField(url, (next) => {
      // 換了網址，剛才檢查的就不算了。
      url = next;
      checked = null;
      use.disabled = true;
      result.replaceChildren();
      if (checking) void cancelServer();
    }, { font: "system", label: "資源包的網址", placeholder: "https://… 可以直接下載的網址" });
    const check = kit.button("檢查", async () => {
      check.disabled = true;
      checking = true;
      // 下載可能很久，而且做完之前不能建立、備份等。
      result.replaceChildren(kit.message("info", "正在下載並檢查…"), kit.button("取消檢查", () => cancelServer()));
      const wanted = url.trim();
      try {
        const found = await checkResourcePack(id, wanted);
        if (wanted !== url.trim()) return;
        checked = found;
        use.disabled = false;
        result.replaceChildren(kit.message("done", `可以使用，${(found.size / 1e6).toFixed(1)} MB。${found.about}`),
          ...(found.fits === false ? [kit.message("warning", "它說自己不支援這個遊戲版本，玩家會看到提醒。")] : []));
      } catch (error) {
        if (wanted !== url.trim()) return;
        result.replaceChildren(...((error as ServerRefusal).kind === "cancelled" ? [] : [kit.message("error", reasonOf(error))]));
      } finally { checking = check.disabled = false; }
    });
    let prompt = plain(values["resource-pack-prompt"] ?? "");
    const save = async (changes: Record<string, string>): Promise<boolean> => {
      try {
        await saveServerSettings(id, changes, null);
        kit.toast("已經存檔", "重新啟動伺服器後生效");
        return true;
      } catch (error) {
        failed("沒有存檔", error);
        return false;
      }
    };
    // 有好幾行時，單行的輸入框會把換行弄丟。
    const words = (prompt.includes("\n") ? kit.textArea : kit.textField)(prompt, (next) => { prompt = next; }, { font: "system" });
    // 遊戲要的是文字元件；一般的文字包成 JSON 才不會讀錯。
    words.input.addEventListener("change", () => void save({ "resource-pack-prompt": prompt && !isComponent(prompt) ? JSON.stringify({ text: prompt }) : prompt }));
    const must = kit.checkbox("一定要使用：拒絕的玩家會離線", values["require-resource-pack"] === "true", async (next) => {
      if (!(await save({ "require-resource-pack": String(next) }))) must.setChecked(!next);
    });
    resource.replaceChildren(
      kit.heading("伺服器資源包"),
      kit.text("伺服器只能給玩家一個網址，不會自己傳檔案。請先把資源包放到自己的網路空間，再貼上網址。公開之前，先看地圖或模組的授權。", "soft", { wrap: true }),
      kit.row(field, check), result,
      kit.row(use, ...(now ? [kit.button("不用資源包", async () => {
        await setResourcePack(id, null).catch((error) => failed("沒有存檔", error));
        await drawResource();
      })] : [])),
      ...(now ? [
        must,
        kit.field("詢問時顯示的文字（可以不填）", words),
      ] : []));
  };

  let reading = 0;
  const load = async () => {
    const mine = ++reading;
    try {
      const next = await serverPacks(id);
      // 晚到的是舊的，可能是上一個世界的。
      if (mine !== reading) return;
      data = next;
      if (!kept()) enabled = data.enabled;
      draw();
      if (ready()) await live.ask((ask) => ({ do: "packs", id: ask })).catch(() => {});
    } catch (error) { list.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  live.onPacks((names) => {
    enabled = names;
    draw();
    // 停止時記下來的可能剛做好，不能再列成「下次啟動後」。
    if (!data?.pending.length) return;
    const mine = ++reading;
    void serverPacks(id).then((next) => { if (mine === reading) { data = next; draw(); } }, () => {});
  });
  const update = () => {
    void load();
    if (!editing()) void drawResource();
  };
  context.onChange(() => void load());
  let was = ready();
  live.onStatus(() => {
    if (ready() === was) return;
    was = ready();
    // 藏著的時候不用問，切過來會重讀。
    if (list.isConnected) void load();
  });
  return {
    node: kit.scrollArea("資料包與資源包", kit.heading("資料包"), note, kit.row(kit.button("加入 zip", () => add("open")), kit.button("加入資料夾", () => add("folder"))), list, resource),
    shown: update,
    closed: () => {
      if (checking) void cancelServer();
      checking = false;
    },
  };
}
