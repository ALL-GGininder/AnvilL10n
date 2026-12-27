// 把物品產生器做好的指令送給線上的一位玩家。只能由使用者按；Agent 沒有這個功能。
import { type ServerCard, serverList } from "../../api";
import * as kit from "../../kit";
import { live } from "./live";
import { reasonOf } from "./words";

const EVERYONE = "@everyone";

export async function sendDialog(command: string, version: string): Promise<void> {
  const kind = /^\/?(\w+)/.exec(command)?.[1];
  const running = await serverList().then((cards) => cards.filter((card) => card.condition === "kept" && card.status?.state === "running"), () => [] as ServerCard[]);
  const problem = kit.text("", "error", { wrap: true });
  const same = running.filter((card) => card.version === version);
  if (!same.length) {
    const box = kit.dialog({
      title: "沒有可以送的伺服器",
      body: [kit.message("info", running.length
        ? `執行中的是 ${[...new Set(running.map((card) => card.version))].join("、")}，指令是 ${version}。請先把產生器換成同一個版本，檢查過再送。`
        : "沒有執行中的伺服器。請到「伺服器」分頁啟動，或改用「複製指令」。")],
      actions: [kit.button("知道了", () => box.close())],
    });
    return;
  }
  let card = same[0];
  let player = "";
  const who = kit.el("div");
  const drawPlayers = () => {
    const names = card.status?.players ?? [];
    player = names[0] ?? "";
    ok.disabled = !player;
    // 生物和方塊要出現在某個人旁邊，所以只有物品可以給全部的人。
    const options = [...names.map((name) => ({ value: name, label: name })), ...(kind === "give" && names.length > 1 ? [{ value: EVERYONE, label: "全部的人" }] : [])];
    who.replaceChildren(names.length ? kit.dropdown(options, player, (next) => { player = next; }, "給：") : kit.message("info", "現在沒有人在線上。"));
  };
  /** 送出之後不能再換伺服器或玩家。 */
  const lock = (on: boolean) => box.querySelectorAll<HTMLButtonElement>(".kit-dropdown").forEach((node) => { node.disabled = on; });
  const ok = kit.button("送出", async () => {
    // 連線和回答都要等一下，一律送給按下時選的那一位。
    const to = player;
    ok.disabled = true;
    lock(true);
    kit.setText(problem, "");
    const line = live(card.id);
    try {
      await line.open();
      await line.ask((id) => ({ do: "deliver", id, command, version, to: to === EVERYONE ? null : to }));
      box.close();
      kit.toast("送出去了", to === EVERYONE ? "全部的人" : to);
    } catch (error) {
      kit.setText(problem, reasonOf(error));
      lock(false);
      ok.disabled = false;
    } finally { line.close(); }
  }, { tone: "primary" });
  const box = kit.dialog({
    title: "送到伺服器",
    body: [
      ...(same.length > 1 ? [kit.dropdown(same.map(({ id, name }) => ({ value: id, label: name })), card.id, (id) => { card = same.find((one) => one.id === id)!; drawPlayers(); }, "伺服器：")] : [kit.text(card.name, "normal", { wrap: true })]),
      who,
      ...(kind === "setblock" ? [kit.message("warning", "會蓋掉玩家旁邊的方塊，位置和指令寫的相同。")] : []),
      ...(kind === "summon" ? [kit.text("會出現在玩家旁邊。", "soft")] : []),
      problem,
    ],
    actions: [kit.button("取消", () => box.close()), ok],
  });
  drawPlayers();
}
