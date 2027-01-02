// 玩家頁：線上玩家、白名單、OP、封鎖和操作紀錄。
import {
  type PlayerAct, type PlayerActKind, type PlayerEntry, type ServerPlayers, actOnPlayer, forgetPlayerAct, repairPlayers, serverHistory, serverPlayers,
} from "../../api";
import * as kit from "../../kit";
import { confirm, failed, redraw } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf, timeText } from "./words";

const VIEWS = [["online", "線上"], ["allowed", "白名單"], ["ops", "OP"], ["banned", "封鎖"], ["banned_ips", "封鎖 IP"], ["history", "紀錄"]] as const;
type View = (typeof VIEWS)[number][0];
const FILES: Record<string, string> = { "whitelist.json": "白名單", "ops.json": "OP", "banned-players.json": "封鎖的玩家", "banned-ips.json": "封鎖的 IP" };
const DONE: Record<PlayerActKind, string> = {
  allow: "加進白名單", disallow: "從白名單移除", op: "設成 OP", deop: "取消 OP", ban: "封鎖", pardon: "解除封鎖", ban_ip: "封鎖 IP", pardon_ip: "解除封鎖 IP",
  kick: "踢出", level: "改 OP 等級", gate_on: "打開白名單", gate_off: "關閉白名單", deliver: "送東西給", unknown: "其他",
};
const OUTSIDE = "伺服器正在 AnvilKit 外面執行，在這裡改沒有用。請在它的主控台做，或先停止它。";
const LIMITS = [["0", "一直封鎖"], ["3600", "1 小時"], ["86400", "1 天"], ["604800", "7 天"], ["2592000", "30 天"]] as const;

const actText = (act: PlayerAct) => {
  const who = "name" in act ? act.name : "target" in act ? act.target : "ip" in act ? act.ip : "";
  const kind = act.act === "gate" ? (act.on ? "gate_on" : "gate_off") : act.act;
  return `${DONE[kind]}${who && `：${who}`}${act.act === "level" ? `（${act.level} 級）` : ""}`;
};

export function playersSection(context: Context): Section {
  const { id, live } = context;
  let view: View = "online";
  let words = "";
  let data: ServerPlayers | null = null;
  const notes = kit.stack();
  const add = kit.stack();
  const list = kit.stack();
  const search = kit.textField("", (next) => { words = next.toLowerCase(); drawList(); }, { label: "搜尋玩家", placeholder: "搜尋" });

  const kept = () => context.card().condition === "kept";
  const ready = () => kept() && live.status?.state === "running";
  /** 執行中送給伺服器，停止時改檔案或記下來。 */
  const act = async (next: PlayerAct) => {
    try {
      if (context.card().condition === "outside") throw OUTSIDE;
      if (kept() && next.act !== "level") await live.ask((ask) => ({ do: "player", id: ask, act: next }));
      else if (!(await actOnPlayer(id, next))) kit.toast("記下來了", "下次啟動後套用");
      return true;
    } catch (error) {
      failed(`沒有做到：${actText(next)}`, error);
      return false;
    } finally { await load(); }
  };
  const isOp = (name: string) => data?.ops.some((entry) => entry.name.toLowerCase() === name.toLowerCase()) ?? false;

  const ban = (name: string) => {
    let [reason, limit] = ["", "0"];
    const box = kit.dialog({
      title: `封鎖 ${name}`,
      body: [
        ...(isOp(name) ? [kit.message("warning", `${name} 是 OP，可能就是你自己。封鎖之後就進不來了。`)] : []),
        kit.field("多久", kit.dropdown(LIMITS.map(([value, label]) => ({ value, label })), limit, (next) => { limit = next; })),
        kit.field("原因（可以不填，對方看得到）", kit.textField("", (next) => { reason = next; })),
      ],
      actions: [kit.button("取消", () => box.close()), kit.button("封鎖", () => {
        box.close();
        void act({ act: "ban", name, reason, until: limit === "0" ? null : Math.floor(Date.now() / 1000) + Number(limit) });
      })],
    });
  };
  const deop = (name: string) => {
    const go = () => act({ act: "deop", name });
    if (data!.ops.length > 1) return go();
    confirm(`取消 ${name} 的 OP？`, ["這是最後一位 OP。之後在遊戲裡就沒有人能管理伺服器，只能從 AnvilKit 再加回來。"], "取消 OP", go);
  };
  const level = (entry: PlayerEntry) => {
    let [next, bypass] = [String(entry.level ?? 4), entry.bypass ?? false];
    const box = kit.dialog({
      title: `${entry.name} 的 OP 等級`,
      body: [
        kit.dropdown([{ value: "1", label: "1 級：可以改重生點附近" }, { value: "2", label: "2 級：可以用指令方塊和作弊指令" }, { value: "3", label: "3 級：可以踢出和封鎖玩家" }, { value: "4", label: "4 級：可以停止伺服器" }], next, (value) => { next = value; }),
        kit.checkbox("人數滿了也能進來", bypass, (checked) => { bypass = checked; }),
        ...(kept() ? [kit.message("info", "伺服器執行中不能改，會在下次啟動之前套用。")] : []),
      ],
      actions: [kit.button("取消", () => box.close()), kit.button("存檔", () => { box.close(); void act({ act: "level", name: entry.name, level: Number(next), bypass }); }, { tone: "primary" })],
    });
  };

  const buttons = (name: string): HTMLElement[] => {
    const has = (entries: PlayerEntry[]) => entries.some((entry) => entry.name.toLowerCase() === name.toLowerCase());
    return [
      kit.button("踢出", () => act({ act: "kick", name, reason: "" }), { disabled: !ready() }), kit.button("封鎖", () => ban(name)),
      ...(data && !has(data.ops) ? [kit.button("設成 OP", () => act({ act: "op", name }))] : []),
      ...(data && !has(data.allowed) ? [kit.button("加進白名單", () => act({ act: "allow", name }))] : []),
    ];
  };
  const entryRow = (entry: PlayerEntry): HTMLElement => {
    const { name } = entry;
    const note = view === "ops" ? `${entry.level ?? "?"} 級${entry.bypass ? "．不受人數限制" : ""}`
      : view === "banned" || view === "banned_ips" ? [entry.until ? `到 ${timeText(entry.until)}` : "一直封鎖", entry.reason].filter(Boolean).join("．") : "";
    const actions = {
      online: () => buttons(name),
      allowed: () => [kit.button("移除", () => act({ act: "disallow", name }))],
      ops: () => [kit.button("等級", () => level(entry)), kit.button("取消 OP", () => deop(name))],
      banned: () => [kit.button("解除", () => act({ act: "pardon", name }))],
      banned_ips: () => [kit.button("解除", () => act({ act: "pardon_ip", ip: name }))],
      history: () => [],
    }[view]();
    return kit.row(kit.text(name, "normal", { wrap: true }), kit.text(note, "muted", { wrap: true }), kit.spacer(), ...actions);
  };

  /** 使用者可能已經用記事本改好了，問之前先重讀。 */
  const repair = async (file: string) => {
    await load();
    const items = data!.broken.filter((item) => item.file === file);
    if (!items.length) return kit.toast(`${FILES[file]}已經沒有壞掉的`, "檔案在外面改過了");
    const whole = items.some((item) => item.index === null);
    confirm(whole ? `把${FILES[file]}換成空的？` : `移除 ${items.length} 筆？`, [
      ...(whole ? [file === "whitelist.json" ? "白名單會是空的，要重新加人。" : file.startsWith("banned") ? "以前封鎖的人都進得來了。" : "所有人都不再是 OP。"] : []),
      "會先複製一份原檔，放在伺服器的資料夾裡。",
    ], whole ? "換成空的" : "移除", async () => {
      try { kit.toast("修好了", `原檔在 ${await repairPlayers(id, file, whole ? null : items.map((item) => item.index!))}`, 10); } catch (error) { failed("沒有修好", error); }
      await load();
    });
  };
  const drawNotes = () => {
    if (!data) return;
    const broken = new Map<string, typeof data.broken>();
    data.broken.forEach((item) => broken.set(item.file, [...(broken.get(item.file) ?? []), item]));
    notes.replaceChildren(
      ...(context.card().condition === "outside" ? [kit.message("info", OUTSIDE)] : []),
      ...(!data.whitelist && view === "allowed" ? [kit.row(kit.message("warning", "白名單現在沒有打開，任何人都進得來。"), kit.button("打開白名單", () => act({ act: "gate", on: true })))] : []),
      ...(data.whitelist && view === "allowed" ? [kit.row(kit.text("白名單開著，只有裡面的人和 OP 進得來。26.3 起，新的伺服器預設就是打開的。", "soft", { wrap: true }), kit.spacer(), kit.button("關閉白名單", () =>
        confirm("關閉白名單？", ["知道位址的人都進得來。裡面的名單會留著。"], "關閉白名單", () => act({ act: "gate", on: false }))))] : []),
      ...[...broken].flatMap(([file, items]) => {
        const whole = items.some((item) => item.index === null);
        const say = whole ? `${FILES[file]}的檔案讀不懂：${items[0].reason}。` : `${FILES[file]}裡有 ${items.length} 筆壞掉：${items.map((item) => `第 ${item.index! + 1} 筆${item.who && `（${item.who}）`}${item.reason}`).join("、")}。`;
        return [kit.message("error", say), kit.button(whole ? `把${FILES[file]}換成空的` : "移除壞掉的", () => repair(file), { disabled: context.card().condition !== "stopped" })];
      }),
      ...(data.pending.length ? [kit.heading("下次啟動後套用"), ...data.pending.map((next) => kit.row(kit.text(actText(next), "normal", { wrap: true }), kit.spacer(), kit.button("不要了", async () => {
        await forgetPlayerAct(id, next).catch((error) => failed("沒有取消", error));
        await load();
      })))] : []));
  };

  const drawAdd = () => {
    const kinds = { allowed: "allow", ops: "op", banned: "ban", banned_ips: "ban_ip" } as const;
    if (view === "online" || view === "history") return add.replaceChildren();
    const kind = kinds[view];
    let name = "";
    const go = async () => {
      const wanted = name.trim();
      if (kind === "ban_ip") {
        if (wanted.includes(":")) return field.setInvalid("遊戲的指令不支援 IPv6"), void kit.toast("不能封鎖 IPv6 位址", "遊戲的指令不支援");
        if (await act({ act: "ban_ip", target: wanted, reason: "" })) field.setValue("");
        return;
      }
      // 手機版的玩家前面多一個「.」。
      if (!/^(?=.{3,16}$)\.?[A-Za-z0-9_]+$/.test(wanted)) return field.setInvalid("玩家名稱是 3 到 16 個英文字母、數字或底線"), void kit.toast("這不是玩家名稱", "要 3 到 16 個英文字母、數字或底線");
      if (kind === "ban") return ban(wanted);
      if (await act({ act: kind, name: wanted })) field.setValue("");
    };
    const field = kit.textField("", (next) => { name = next; field.setInvalid(null); }, { label: "名稱", placeholder: kind !== "ban_ip" ? "玩家名稱" : kept() ? "IPv4 位址，或線上玩家的名稱" : "IPv4 位址" });
    field.input.addEventListener("keydown", (event) => { if (event.key === "Enter" && !event.isComposing) button.click(); });
    const button = kit.button({ allow: "加進白名單", op: "設成 OP", ban: "封鎖", ban_ip: "封鎖 IP" }[kind], go, { tone: "primary" });
    add.replaceChildren(kit.row(field, button));
  };

  let turn = 0;
  const drawList = async () => {
    const mine = ++turn;
    if (view === "history") {
      const all = await serverHistory(id).catch((error) => kit.message("error", `讀不到紀錄：${reasonOf(error)}`));
      if (mine !== turn) return;
      if (!Array.isArray(all)) return list.replaceChildren(all);
      const lines = all.map((done) => ({ done, text: `${timeText(done.time)}　${DONE[done.act] ?? DONE.unknown}${done.who ? ` ${done.who}` : done.act === "deliver" ? "全部的人" : ""}　${done.here ? "AnvilKit" : "遊戲或主控台"}${done.problem ? `　沒有做到：${done.problem}` : ""}` }));
      const found = lines.filter(({ text }) => text.toLowerCase().includes(words));
      return list.replaceChildren(...(found.length ? found.slice(0, 300).map(({ done, text }) => kit.text(text, done.problem ? "error" : "soft", { wrap: true })) : [kit.text("沒有紀錄", "muted")]));
    }
    const entries: PlayerEntry[] = view === "online" ? (live.status?.players ?? []).map((name) => ({ name })) : data?.[view] ?? [];
    const found = entries.filter((entry) => `${entry.name}${entry.reason ?? ""}`.toLowerCase().includes(words));
    const empty = view === "online" ? (ready() ? "現在沒有人在線上" : "伺服器沒有在執行") : "沒有人";
    const rows = found.length ? found.map(entryRow) : [kit.text(entries.length ? "找不到" : empty, "muted")];
    // 線上的一直在更新，沒有變的那幾列要留著。
    if (view === "online") redraw(list, rows);
    else list.replaceChildren(...rows);
  };
  const draw = () => { drawNotes(); void drawList(); };
  let reading = 0;
  const load = async () => {
    const mine = ++reading;
    try {
      const next = await serverPlayers(id);
      // 晚到的是舊的。
      if (mine !== reading) return;
      data = next;
      draw();
    } catch (error) { notes.replaceChildren(kit.message("error", reasonOf(error))); }
  };

  const links = VIEWS.map(([value, label]) => {
    const node = kit.button(label, () => { view = value; choose(); });
    return { value, node };
  });
  const choose = () => {
    links.forEach(({ value, node }) => {
      node.querySelector(".t")!.className = `t kit-tone-${value === view ? "warning" : "normal"}`;
      node.ariaPressed = String(value === view);
    });
    drawAdd();
    draw();
  };
  let seen = 0;
  live.onStatus(() => {
    const lists = live.status?.lists ?? 0;
    if (lists !== seen) { seen = lists; void load(); } else if (view === "online") void drawList();
  });
  context.onChange(() => void load());
  choose();
  // 要處理的可能很多（停止時加的人都在裡面），和清單一起捲動，才不會把加人的欄位擠出畫面。
  return { node: kit.fill(kit.row(...links.map(({ node }) => node), search), add, kit.scrollArea("玩家", notes, list)), shown: () => void load() };
}
