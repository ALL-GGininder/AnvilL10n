// 元件總表（開發用，不在發佈版裡）：`npm run gallery`。
//
// 網址參數：
//   theme  game（本機遊戲）、fake（自製假遊戲）、builtin（內建風格）、app（在主程式裡，經過 mcasset 協定）
//   page   sheet 元件總表、items 主畫面、dialog 附魔彈窗、table 譯文表格、nogame 沒有遊戲、
//          skins、cases、text 像素測試用
//   rows   table 的筆數；font=game 換成遊戲字型
// 文字全部自編。
import "../src/kit/kit.css";
import * as kit from "../src/kit";
import { CASES, SKINS, places } from "./cases";
import { TEXTS } from "./texts";

const query = new URLSearchParams(location.search);
const page = query.get("page") ?? "sheet";
const theme = query.get("theme") ?? "app";
const app = document.querySelector<HTMLElement>("#app")!;
const nothing = () => {};
const vanilla = () => document.documentElement.dataset.theme === "vanilla";
const sword = () => (theme === "app" && vanilla() ? "http://mcasset.localhost/latest/assets/minecraft/textures/item/iron_sword.png" : null);

const LONG = '/give @p iron_sword[custom_name={text:"王者之劍",color:"gold",italic:false},enchantments={sharpness:5},attribute_modifiers=[{type:"attack_damage",id:"base_attack_damage",amount:6,operation:"add_value",slot:"mainhand"},{type:"attack_speed",id:"base_attack_speed",amount:-2.4,operation:"add_value",slot:"mainhand"}]]';
const TIP: kit.TipText[][] = [
  [{ text: "王者之劍", color: "gold" }], [{ text: "鋒利 V", color: "gray" }], [],
  [{ text: "在慣用手時：", color: "gray" }], [{ text: " 7 攻擊傷害", color: "dark_green" }], [{ text: " 1.6 攻擊速度", color: "dark_green" }],
];
const VERSIONS: kit.Option<string>[] = ["26.4", "26.3", "26.1", "1.21.8", "1.21.5", "1.21.4", "1.21.1", "1.20.6"].map((value, i) =>
  ({ value, label: value, note: i % 3 === 1 ? "推定" : "已驗證", noteTone: i % 3 === 1 ? "muted" : "done" }));

const damage = (value: number | undefined = 7) => kit.slider("攻擊傷害", value, nothing, { min: 0, max: 20, step: 0.5, fallback: 6 });

function sheet() {
  const section = (name: string, ...nodes: HTMLElement[]) => kit.el("section", {}, kit.text(name, "muted"), ...nodes);
  const tabs = kit.tabs([
    { id: "a", title: "已選", mount: nothing }, { id: "b", title: "未選", mount: nothing }, { id: "c", title: "地圖翻譯", mount: nothing }]);
  tabs.setProgress("c", "正在下載", 43);
  const bad = kit.textField("300", nothing, { label: "錯誤" });
  bad.setInvalid("最高 255");
  const icon = () => kit.itemIcon(sword());
  const drop = kit.dropTarget(kit.itemIcon(sword(), { size: 64 }), { hint: "放開以加上附魔", onDrop: (name) => kit.toast("已加上附魔", name) });
  drop.style.width = "calc(64 * var(--g))";
  return kit.el("div", { className: "sheet" },
    section("按鈕：一般、主要、停用", kit.button("複製指令", nothing), kit.button("複製指令", nothing, { tone: "primary" }), kit.button("複製指令", nothing, { disabled: true })),
    section("頁籤：已選、未選、下載中", tabs),
    section("文字欄：一般、提示、錯誤", kit.textField("王者之劍", nothing, { label: "名稱" }), kit.textField("", nothing, { label: "敘述", placeholder: "每行一段，可留空" }), bad),
    section("數值與開關", damage(), kit.row(kit.checkbox("關", false, nothing), kit.checkbox("開", true, nothing)), kit.numberField(5, nothing, { label: "等級", min: 1, max: 255, buttons: true })),
    section("附魔列：一般、已套用、互斥",
      kit.enchantRow({ name: "掠奪", onClick: nothing, drag: "掠奪" }), kit.enchantRow({ name: "鋒利", level: "V", onClick: nothing, drag: "鋒利" }),
      kit.enchantRow({ name: "不死剋星", warning: "原版不能和「鋒利」並存，但用指令仍可套用。", onClick: nothing, drag: "不死剋星" })),
    section("物品格：一般、已選取", kit.slotGrid("搜尋結果", [
      kit.slot({ label: "鐵劍", icon: icon(), onClick: nothing }), kit.slot({ label: "附魔書", icon: kit.bookIcon(), onClick: nothing, selected: false }),
      kit.slot({ label: "鐵劍", icon: icon(), onClick: nothing, selected: true })]), kit.progress("進度", 64)),
    section("交易與挑選的清單", kit.deck("交易",
      kit.tradeRow("第 1 筆交易", [kit.slot({ label: "鐵劍 × 12", icon: icon(), count: 12, onClick: nothing }), kit.slot({ label: "沒有", icon: kit.el("b", { className: "kit-item" }), onClick: nothing })],
        kit.slot({ label: "附魔書", icon: kit.bookIcon(), onClick: nothing, selected: true }), "不限次數"),
      kit.entry("殭屍", "75%", "血量 40、裝備 2 件", nothing, { icon: icon(), selected: true }), kit.entry("骷髏", "25%", "", nothing, { icon: icon(), selected: false }))),
    section("容器面板與捲軸", kit.panel("container", "附魔", kit.scrollArea("附魔清單", ...["鋒利", "掠奪", "擊退", "燃燒", "耐久"].map((name) => kit.enchantRow({ name, onClick: nothing }))))),
    section("說明、提醒、錯誤、完成", kit.message("info", "照原版"), kit.message("warning", "仍可套用"), kit.message("error", "不能輸出"), kit.message("done", "已複製")),
    section("版本選單", kit.dropdown(VERSIONS, "26.4", nothing, "指令版本：")),
    section("選色器", kit.row(kit.textField("王者之劍", nothing, { label: "名稱" }), kit.colorButton("名稱的顏色", "gold", nothing)), kit.panel("menu", kit.colorPicker("gold", nothing))),
    section("拖放目標（拖一列附魔過來）", drop),
    section("說明框與文字樣式", kit.tooltipBox([
      [{ text: "Bold 粗體", bold: true }, { text: " Italic 斜體", italic: true, color: "aqua" }],
      [{ text: "Under 底線", underlined: true, color: "yellow" }, { text: " Strike 刪除", strikethrough: true, color: "red" }]]),
      kit.button("通知", () => kit.toast("Claude Code 交回 40 筆", "38 筆合格，2 筆要修改"))),
    section("多行文字", kit.textArea("第一行 line 1\n第二行 line 2", nothing, { label: "敘述", rows: 2 })),
    section("系統字型的指令列", kit.textField(LONG, nothing, { label: "指令", readOnly: true, font: "system" }), kit.textField(LONG, nothing, { label: "指令", readOnly: true })),
    section("篩選", kit.filters("篩選", [{ value: "all", label: "全部", count: 640 }, { value: "todo", label: "待翻", count: 214 }], "all", nothing)),
    section("介面大小", kit.dropdown([{ value: "2", label: "2 倍" }, { value: "4", label: "4 倍" }], String(kit.scale()), (value) => kit.setScale(Number(value) as kit.Scale), "大小：")));
}

function itemsScreen(missing: boolean): kit.Tab[] {
  const enchants = ["鋒利", "橫掃之刃", "掠奪", "擊退", "燃燒", "耐久", "修補", "不死剋星", "節肢剋星", "消失詛咒", "", "保護", "效率", "輕盈"];
  const list = kit.scrollArea("附魔清單", ...enchants.map((name) => name === "" ? kit.text("其他附魔", "ink") : kit.enchantRow({
    name, onClick: nothing, drag: name, ...(name === "鋒利" ? { level: "V" } : {}), ...(name.endsWith("剋星") ? { warning: "原版不能和「鋒利」並存，但用指令仍可套用。" } : {}) })));
  const basics = [damage(), kit.slider("攻擊速度", 1.6, nothing, { min: 0, max: 4, step: 0.1 }), kit.slider("耐久上限", undefined, nothing, { min: 1, max: 1000, fallback: 250 }), kit.checkbox("無法破壞", false, nothing)];
  const left = missing
    ? kit.panel("menu", kit.message("warning", "找不到 Minecraft"),
        kit.text("物品圖示和中文搜尋需要讀取你電腦上的遊戲。現在可以用英文 ID 搜尋，指令照常產生。", "soft", { wrap: true }),
        kit.button("選擇遊戲資料夾", nothing, { tone: "primary" }), kit.field("用英文 ID 搜尋", kit.textField("iron_sword", nothing)), ...basics)
    : kit.panel("menu", kit.field("名稱", kit.row(kit.textField("王者之劍", nothing), kit.colorButton("名稱的顏色", "gold", nothing))),
        kit.field("敘述", kit.textField("", nothing, { placeholder: "每行一段，可留空" })), ...basics);
  const main = [kit.dropTarget(kit.itemIcon(sword(), { size: 112, glint: true }), { hint: "放開以加上附魔", onDrop: (name) => kit.toast("已加上附魔", name) }), kit.tooltipBox(TIP)];
  const footer = [kit.message("warning", `指令有 ${LONG.length} 字，超過聊天欄的 256 字，請貼進指令方塊。`),
    kit.row(kit.textField(LONG, nothing, { label: "指令", readOnly: true }), kit.button("複製指令", () => kit.toast("已複製"), { tone: "primary" }))];
  return [
    { id: "items", title: "物品產生器", mount(panel, tools) {
      tools.append(kit.dropdown(VERSIONS, "26.4", nothing, "指令版本："), kit.button("重置", nothing));
      panel.append(kit.screen({ left, main, right: kit.panel("container", "附魔", list), footer }));
    } },
    { id: "map", title: "地圖翻譯", mount: tableScreen },
  ];
}

const SAMPLES: Omit<kit.TableRow, "id">[] = [
  { where: "書本，第 3 頁", text: "The lighthouse has been dark for eleven nights. If you can read this, light it again before the fleet returns.", translation: "燈塔已經熄滅十一個晚上了。如果你讀到這段話，請在船隊回來之前重新點亮它。" },
  { where: "告示牌", text: "Fresh bread, two emeralds a loaf", translation: "現烤麵包，一條兩顆綠寶石" },
  { where: "物品名稱", text: "Old Harbor Key", translation: "舊港口鑰匙" },
  { where: "對話", text: "Meet %s at the north pier after sunset.", translation: "日落後到北碼頭會合。", note: { kind: "error", text: "少了「%s」。請把它放回句子裡。" } },
  { where: "任務說明", text: "Bring the Old Harbor Key to the keeper.", translation: "把港口舊鑰匙交給看守人。", note: { kind: "warning", text: "名稱已改成「舊港口鑰匙」，請確認這一句。" } },
  { where: "告示牌", text: "Mind the third step", translation: "小心第三階" },
  { where: "村民對話", text: "The tide took my nets again. Third time this month!", translation: "潮水又把我的漁網捲走了，這個月第三次！" },
  { where: "書本，第 4 頁", text: "Oil is stored below the stairs. Do not let the rain in.", translation: "燈油放在樓梯下面，別讓雨水滲進去。" },
  { where: "物品說明", text: "Smells faintly of salt", translation: "帶著淡淡的海鹽味" },
];

function tableScreen(panel: HTMLElement) {
  const rows = Array.from({ length: Number(query.get("rows") ?? 824) }, (_, i) => ({ id: String(i), ...SAMPLES[i % SAMPLES.length] }));
  const table = kit.translationTable({
    label: "譯文對照", count: rows.length, row: (index) => rows[index], font: query.get("font") === "game" ? "game" : "system",
    onEdit(id, translation) { rows[Number(id)].translation = translation; },
  });
  const side = kit.panel("menu", kit.filters("篩選", [{ value: "all", label: "全部", count: 640 }, { value: "todo", label: "待翻", count: 214 },
    { value: "person", label: "待你確認", count: 9 }, { value: "failed", label: "不合格", count: 5 }], "all", nothing),
    kit.spacer(), kit.button("匯出表格", nothing), kit.button("匯入表格", nothing), kit.button("還原", nothing));
  panel.append(kit.screen({
    header: kit.row("海風小鎮", kit.stack(kit.text("已翻好 412／640", "done"), kit.progress("翻譯進度", 64))),
    left: side, leftWidth: 122, main: table,
    footer: kit.row(kit.button("連接其他 Agent", nothing), kit.button("測試連線", nothing), kit.spacer(), kit.button("退回重翻", nothing), kit.button("建立中文地圖", nothing, { tone: "primary" })),
  }));
}

/** 像素測試：把節點放在固定的位置（GUI 像素）。 */
function at(node: HTMLElement, x: number, y: number, width?: number, height?: number) {
  node.style.left = `calc(${x} * var(--g))`;
  node.style.top = `calc(${y} * var(--g))`;
  if (width) node.style.width = `calc(${width} * var(--g))`;
  if (height) node.style.height = `calc(${height} * var(--g))`;
  return node;
}

function skins() {
  const spots = [...places(SKINS)];
  return kit.el("div", { className: "plain" }, ...SKINS.map(({ skin, width, height }, i) => {
    const node = at(kit.el("div", { className: "skin" }), ...spots[i], width, height);
    node.style.setProperty("--s", `var(--s-${skin})`);
    node.style.setProperty("--w", `var(--w-${skin})`);
    return node;
  }));
}

/** 每個基本元件，外面包一層固定大小的框。 */
function cases() {
  const spots = [...places(CASES)];
  return kit.el("div", { className: "plain" }, ...CASES.map((item, i) => {
    const node = item.make(kit);
    if (item.width && node.matches("button, .kit-text, .kit-number, .kit-slider, .kit-container")) at(node, 0, 0, item.width, node.matches(".kit-container") ? item.height : 0);
    return at(kit.el("div", {}, node), ...spots[i], item.width, item.height);
  }));
}

function texts() {
  return kit.el("div", { className: "plain" }, ...TEXTS.map((line, i) => {
    const node = at(kit.tipLine([line]), 10, 9 + 16 * i);
    if (line.flat) node.querySelector(".t")!.classList.add("kit-tone-ink");
    return node;
  }));
}

const pages: Record<string, () => HTMLElement> = {
  sheet, skins, cases, text: texts,
  items: () => kit.tabs(itemsScreen(false)),
  nogame: () => {
    const node = kit.tabs(itemsScreen(true));
    node.setProgress("map", "正在下載", 43);
    return node;
  },
  table: () => {
    const node = kit.tabs(itemsScreen(false));
    node.select("map");
    return node;
  },
  dialog: () => {
    setTimeout(() => {
      const level = kit.numberField(300, nothing, { min: 1, max: 255, buttons: true, label: "等級" });
      level.setInvalid("最高 255");
      const box = kit.dialog({
        title: "不死剋星", icon: kit.bookIcon(),
        body: [level, kit.text("原生最高 V，指令最高 255。", "muted"), kit.message("error", "等級超過 255，遊戲會拒絕這道指令。"),
          kit.message("warning", "原版不能和「鋒利」並存，但用指令仍可套用。")],
        actions: [kit.button("取消", () => box.close()), kit.button("套用", nothing, { disabled: true })],
      });
    });
    return kit.tabs(itemsScreen(false));
  },
};

kit.setScale(query.get("scale") === "4" ? 4 : 2);
const info = await kit.startKit(theme === "app" ? undefined : `/theme/${theme}`);
app.append(pages[page]());
await document.fonts.ready;
// 給測試程式：畫面準備好了，並交出元件讓它操作。
Object.assign(window, { kit, info, ready: true });
