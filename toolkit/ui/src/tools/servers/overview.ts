// 總覽：狀態、啟動前的問題、EULA、怎麼加入、最近的事件。
import { type ServerProblem, acceptEula, checkServer, downloadServerAgain, endLostServer, installServerJava, removeServer, renameServer, serverEvents, serverPlace, showEula, showInFolder } from "../../api";
import * as kit from "../../kit";
import { isAway } from "../shared/away";
import { backupWarnings, confirm, copyText, failed, job, redraw } from "./desk";
import type { Context, Section } from "./server";
import { usageLine } from "./usage";
import { TROUBLES, eventText, eventTone, howLong, problemText, reasonOf, savingText, timeText } from "./words";

/** 伺服器結束之後才可能寫下的，和它怎麼結束的無關。 */
const ASIDE = new Set(["backed_up", "backup_failed", "cloud_failed", "act_failed", "restore_undone", "records_reset"]);

/** 事件先列幾筆。 */
const EVENTS = 30;

export function overviewSection(context: Context): Section {
  const { id, live } = context;
  const state = kit.stack();
  const events = kit.stack();
  let visible = true;
  const usage = usageLine(id, () => visible && context.card().condition === "kept");
  const node = kit.scrollArea("總覽", state, usage.node, kit.heading("最近的事件"), events);
  /** 第幾次開始畫，以及畫面上是第幾次的。狀態一直來時，舊的還沒被新的蓋掉就照樣換上去，否則永遠畫不出來。 */
  let [turn, drawn] = [0, 0];
  /** 伺服器的檔案放在會同步到雲端的資料夾時，是哪裡。 */
  const synced = serverPlace(id).then((place) => (place.synced ? place.files : null)).catch(() => null);

  const eula = () => kit.panel("menu",
    kit.text("使用前要先同意 Minecraft 的 EULA", "warning", { wrap: true }),
    kit.text("這是 Mojang 的使用條款，內容請看官方頁面。只對這個伺服器有效，AnvilKit 不會替你同意。", "soft", { wrap: true }),
    kit.row(kit.button("看官方的 EULA", () => showEula().catch((error) => failed("沒有開啟", error))),
      kit.button("我已閱讀並同意", async () => {
        await acceptEula(id).catch((error) => failed("沒有同意", error));
        void draw();
      })));

  /** 可以從官方拿回來的，問題下面直接放按鈕。 */
  const remedy = (problem: ServerProblem): HTMLElement[] => {
    const get = (label: string, title: string, run: typeof installServerJava) => [kit.button(label, async () => {
      if (await job(title, (progress) => run(id, progress))) kit.toast("下載好了");
      await draw();
    })];
    if (problem.what === "folder") return [kit.button("再檢查一次", draw)];
    if (problem.what === "no_java") return get(`下載 Java ${problem.needs}`, "下載 Java", installServerJava);
    return problem.what === "jar" ? get("重新下載", "重新下載伺服器的檔案", downloadServerAgain) : [];
  };

  /** 停止時：問題，或可以啟動了。 */
  const idle = (problems: ServerProblem[]): HTMLElement[] => {
    const others = problems.filter((problem) => problem.what !== "eula");
    return [
      ...(others.length < problems.length ? [eula()] : []),
      ...others.flatMap((problem) => [kit.message("error", problemText(problem)), ...remedy(problem)]),
      ...(problems.length ? [] : [kit.message("done", "準備好了，可以啟動。")]),
    ];
  };

  const address = async (): Promise<HTMLElement[]> => {
    const { lan, port, allowed } = await serverPlace(id);
    const copy = (text: string) => kit.button(text, () => copyText(text, "已複製", text));
    const suffix = port === 25565 ? "" : `:${port}`;
    return [
      kit.row("這台電腦：", copy(`localhost${suffix}`)),
      lan === null
        ? kit.message("info", "這台電腦現在沒有連上區域網路，別人還不能加入。")
        : kit.row("同一個網路的朋友：", copy(lan + suffix)),
      port === 25565
        ? kit.text("連接埠是 25565，不用另外輸入。", "muted", { wrap: true })
        : kit.message("info", `連接埠是 ${port}，後面的「${suffix}」要一起輸入，少了會連不上。每個伺服器的連接埠可能不同，換一個伺服器時要給朋友新的位址。`),
      ...(allowed === null ? [] : [allowed
        ? kit.message("info", `白名單開著，只有裡面的 ${allowed} 個人和 OP 進得來。要讓別人加入，請到「玩家」頁加進白名單。`)
        : kit.message("warning", "白名單開著，但是裡面沒有人，只有 OP 進得來。請到「玩家」頁把朋友加進白名單，或在那裡關閉它。")]),
    ];
  };

  /** 會隨時間改變的那一則：在第幾個，以及現在該寫什麼。 */
  let clock: { at: number; make(): HTMLElement } | null = null;
  const tick = () => {
    const old = clock && state.children[clock.at];
    const next = clock?.make();
    if (old && next && !old.isEqualNode(next)) old.replaceWith(next);
  };
  const timer = setInterval(() => { if (state.isConnected && !isAway(state)) tick(); }, 1000);

  const draw = async () => {
    const mine = ++turn;
    const card = context.card();
    const { condition } = card;
    const status = live.status ?? card.status;
    let body: HTMLElement[];
    let timed: (() => HTMLElement) | null = null;
    if (condition === "unusable") body = [kit.message("error", card.problem ?? "不能使用這個伺服器。")];
    else if (condition === "outside") body = [kit.message("warning", "這個世界正被別的程式使用，可能是在外面開的伺服器或遊戲。關掉它之後才能從這裡啟動。")];
    else if (condition === "lost") {
      body = [
        kit.message("error", "背景程序不見了，但伺服器還在執行。AnvilKit 收不到主控台，也不能送指令。"),
        kit.text("請先請有管理權限的玩家在遊戲裡輸入 /stop，它會存檔後關閉。沒有人在線上時，才用下面的按鈕。備份途中發生的話，自動存檔可能是關著的。", "soft", { wrap: true }),
        kit.button("強制結束", () => confirm("強制結束伺服器？", ["上次存檔之後的改變會不見，世界也可能壞掉。"], "強制結束", async () => {
          await endLostServer(id, true).catch((error) => failed("沒有結束", error));
          context.refresh();
        })),
      ];
    } else if (condition === "kept") {
      const starting = status?.state !== "running";
      if (status?.state === "waiting") timed = () => kit.message("warning", `伺服器當掉了，大約 ${Math.max(0, Math.round((status.again ?? 0) - Date.now() / 1000))} 秒後重開。主控台有當掉的原因。`);
      if (status?.state === "running") timed = () => kit.message("done", `可以加入了，已經執行 ${howLong(Date.now() / 1000 - status.since)}。`);
      body = [
        ...(timed ? [timed()] : []),
        ...(live.trouble !== null ? [
          kit.message("error", `伺服器在執行，但是連不上它的背景程序：${live.trouble}`),
          kit.text("會一直重試。這時看不到主控台，也不能從這裡停止。要停止的話，請在工作列右下角的 AnvilKit 圖示按右鍵，或請有管理權限的玩家在遊戲裡輸入 /stop。", "soft", { wrap: true }),
        ] : status ? [] : [kit.message("info", "正在備份、還原，或準備啟動，做完就會更新。備份的磁碟很久沒有回應時也會這樣。")]),
        ...(status?.state === "waiting" ? [
          kit.row(kit.button("現在重開", () => live.ask((ask) => ({ do: "restart", id: ask })).catch((error) => failed("沒有重開", error)), { tone: "primary" }),
            kit.button("不要重開", () => live.ask((ask) => ({ do: "stop", id: ask })).catch((error) => failed("沒有取消", error)))),
        ] : []),
        ...(status?.stuck ? [
          kit.message("warning", "關閉太久了。可以再等一下，或強制結束。"),
          kit.button("強制結束", () => confirm("強制結束伺服器？", ["還沒存檔的改變會不見，世界也可能壞掉。先看看主控台有沒有在存檔。"], "強制結束", () =>
            live.ask((ask) => ({ do: "kill", id: ask, sure: true })).catch((error) => failed("沒有結束", error)))),
        ] : []),
        ...(status?.state === "starting" ? [kit.message("info", status.saving !== undefined ? `上次錯過了自動備份，正在補做（${savingText(status.saving)}），做完就會啟動。按「停止」的話就不啟動。` : "正在啟動。第一次要產生世界，可能要一兩分鐘。Windows 詢問防火牆時，要讓同一個網路的朋友加入就選「允許」。")] : []),
        ...(status?.state === "stopping" ? [kit.message("info", status.sending ? "正在關閉，還要把備份放上雲端。再按一次「停止」就不等雲端，下次啟動時再放。" : status.starting ? "還在啟動，啟動完就會關閉。模組很多時可能要好幾分鐘。" : "正在存檔並關閉…")] : []),
        ...backupWarnings(status),
        ...(starting ? [] : await address().catch(() => [])),
        ...(starting ? [] : [kit.text(status!.players.length ? `線上 ${status!.players.length} 人：${status!.players.join("、")}` : "現在沒有人在線上", "soft", { wrap: true })]),
      ];
    } else {
      body = await checkServer(id).then(idle, (error) => [kit.message("error", `不能檢查能不能啟動：${reasonOf(error)}`), kit.button("再檢查一次", draw)]);
    }
    if (mine < drawn) return;
    const diary = await serverEvents(id).catch((error) => ({ events: [], last: "", unread: reasonOf(error) }));
    const { events: all, last } = diary;
    if (mine < drawn) return;
    // 「不再自動重開」後面那一筆才是當掉的原因。
    const own = all.filter(({ what }) => !ASIDE.has(what));
    const gaveUp = own[0]?.what === "gave_up" ? own[0] : null;
    const latest = own[gaveUp ? 1 : 0];
    const broken = condition === "stopped" && (latest?.what === "failed" || latest?.what === "crashed");
    if (condition === "stopped" && latest?.what === "cut_short") {
      body.unshift(kit.message("warning", latest.detail && !latest.detail.startsWith("Windows")
        ? `上次沒有正常停止（${latest.detail}）。最後的改變可能沒有存到；世界有問題的話，可以從備份還原。`
        : "上次沒有正常停止，例如 Windows 關機或停電。最後的改變可能沒有存到。關機或登出之前，請先停止伺服器。"));
    }
    if (broken) {
      const lines = kit.logView("主控台的最後幾行");
      lines.setLines(last.split("\n").map((text) => ({ text, tone: "normal" })));
      lines.style.maxHeight = "40vh";
      if (gaveUp) body.unshift(kit.message("error", `不再自動重開：${gaveUp.detail}。`));
      body.unshift(kit.message("error", latest.what === "failed" ? `上次沒有啟動成功：${TROUBLES[latest.trouble ?? "unknown"]}` : `上次自己當掉了（${latest.detail}）。${latest.trouble ? TROUBLES[latest.trouble] : ""}`),
        ...(latest.mods ?? []).map((line) => kit.text(line, "soft", { wrap: true })),
        ...(latest.what === "crashed" || latest.trouble === "mods" || (latest.trouble ?? "unknown") === "unknown" ? [lines, kit.button("複製這幾行", () => copyText(last, "已複製", ""))] : []));
    }
    const place = await synced;
    if (mine < drawn) return;
    if (place !== null && condition !== "unusable") {
      body.push(kit.message("warning", `伺服器的檔案放在 ${place}，看起來會同步到雲端。伺服器執行時一直在寫入，同步軟體可能會鎖住檔案，或傳上去寫到一半的。請在同步軟體的設定裡排除這個資料夾，或下次建立時選別的位置；要放雲端的話，用備份就好。`));
    }
    drawn = mine;
    redraw(state, body);
    clock = timed && { at: 0, make: timed };
    if ("unread" in diary) return events.replaceChildren(kit.text(`讀不到：${diary.unread}`, "error", { wrap: true }));
    events.replaceChildren(...(all.length ? all.slice(0, EVENTS).map((event) => kit.text(`${timeText(event.time)}　${eventText(event)}`, eventTone(event), { wrap: true })) : [kit.text("還沒有", "muted")]));
  };

  const rename = () => {
    let name = context.card().name;
    const ok = kit.button("改名", async () => {
      try {
        await renameServer(id, name);
        box.close();
        context.refresh();
      } catch (error) { failed("沒有改名", error); }
    }, { tone: "primary" });
    const box = kit.dialog({
      title: "改名", body: [kit.field("名稱", kit.textField(name, (next) => { name = next; ok.disabled = next.trim() === ""; }))],
      actions: [kit.button("取消", () => box.close()), ok],
    });
  };
  const remove = () => confirm(`移除「${context.card().name}」？`, [
    "伺服器的檔案和裡面全部的世界會移到資源回收筒。",
    "匯入的伺服器，或放在自己選的資料夾時，只從清單拿掉，那些檔案不動。",
    "備份不會刪除。",
  ], "移除", async () => {
    try {
      await removeServer(id);
      context.leave();
    } catch (error) { failed("沒有移除", error); }
  });
  const files = kit.row(
    kit.button("打開資料夾", () => serverPlace(id).then(({ files }) => showInFolder(files)).catch((error) => failed("沒有開啟", error))),
    kit.button("改名", rename), kit.button("移除", remove));
  node.append(kit.heading("這個伺服器"), files);

  live.onStatus(() => void draw());
  context.onChange(() => {
    if (context.card().condition !== "kept") usage.node.hidden = true;
    void draw();
  });
  void draw();
  return { node, shown: () => { visible = true; void draw(); }, closed: () => { visible = false; usage.stop(); clearInterval(timer); } };
}
