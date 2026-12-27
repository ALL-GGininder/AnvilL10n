// 死亡紀錄：誰、怎麼死的、在哪裡。只有從 AnvilKit 啟動時才有紀錄。
import { type ServerDeath, serverDeaths } from "../../api";
import * as kit from "../../kit";
import type { Context, Section } from "./server";
import { reasonOf, timeText } from "./words";

const DIMENSIONS: Record<string, string> = { "minecraft:overworld": "主世界", "minecraft:the_nether": "地獄", "minecraft:the_end": "終界" };

export function deathsSection(context: Context): Section {
  const { id, live } = context;
  let all: ServerDeath[] = [];
  let [words, player] = ["", ""];
  const list = kit.scrollArea("死亡紀錄");
  const who = kit.dropdown<string>([{ value: "", label: "全部的玩家" }], "", (next) => { player = next; draw(); });
  const draw = () => {
    const found = all.filter((death) => (!player || death.player === player) && `${death.say}${death.text}`.toLowerCase().includes(words));
    list.replaceChildren(...(found.length ? found.map((death) => {
      const { place } = death;
      const spot = place && `${place.x} ${place.y} ${place.z}`;
      return kit.row(kit.text(`${timeText(death.time)}　${death.say}`, "normal", { wrap: true }), kit.spacer(),
        ...(place ? [kit.text(DIMENSIONS[place.dimension] ?? place.dimension, "muted"), kit.button(spot!, async () => {
          await navigator.clipboard.writeText(spot!);
          kit.toast("已複製座標", spot!);
        })] : [kit.text("查不到座標", "muted")]));
    }) : [kit.text(all.length ? "找不到" : "還沒有人死亡。從 AnvilKit 啟動伺服器時才會記錄。", "muted", { wrap: true })]));
  };
  let reading = 0;
  const load = async () => {
    const mine = ++reading;
    try {
      const next = await serverDeaths(id);
      // 晚到的是舊的。
      if (mine !== reading) return;
      all = next;
      const names = [...new Set(all.map((death) => death.player))].sort();
      if (player && !names.includes(player)) player = "";
      who.setOptions([{ value: "", label: "全部的玩家" }, ...names.map((name) => ({ value: name, label: name }))]);
      who.setValue(player);
      draw();
    } catch (error) { list.replaceChildren(kit.message("error", reasonOf(error))); }
  };
  let seen = 0;
  live.onStatus(() => {
    const deaths = live.status?.deaths ?? 0;
    if (deaths !== seen) { seen = deaths; void load(); }
  });
  return { node: kit.fill(kit.row(who, kit.textField("", (next) => { words = next.toLowerCase(); draw(); }, { label: "搜尋死亡紀錄", placeholder: "搜尋" })), list), shown: () => void load() };
}
