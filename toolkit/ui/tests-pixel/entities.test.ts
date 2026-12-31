// 村民商人與生怪磚：在主程式真正的視窗裡，用滑鼠和鍵盤完成一個商人和一個生怪磚，每個 command 都由 Rust 回答。
//
// 只跑這個檔案：`npm run test:app -- entities`。`ANVILKIT_SHOTS` 是要留下截圖的資料夾。
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "vitest";
import type { EntityPreview, Spawner, Villager } from "../src/api";
import { type Browser, openApp } from "./browser";
import { type Prepared, Screen, prepare, q } from "./generator";

let made: Prepared;
beforeAll(() => { made = prepare(); }, 600_000);
afterAll(() => made?.clean());

const OPTIONS = { position: "~ ~1 ~", selector: "@p" };

/** 三個畫面都在頁面裡，只操作看得到的那一個。 */
class Entities extends Screen {
  seen = (selector: string) => `[...document.querySelectorAll(${q(selector)})].filter((node) => node.offsetParent)`;
  slot = (label: string) => `${this.seen(".kit-slot")}.find((b) => b.title.startsWith(${q(label)}))`;
  starts = (text: string) => `${this.seen("button")}.findLast((b) => b.textContent.startsWith(${q(text)}))`;

  async choose(prefix: string, label: string): Promise<void> {
    await this.click(this.starts(prefix));
    await this.click(`[...document.querySelectorAll(".kit-popup [role=option]")].find((o) => o.querySelector(".t").textContent === ${q(label)})`);
  }

  async find(label: string, id: string): Promise<void> {
    await this.fill(label, id);
    await this.until(`document.querySelector(".kit-results [role=option]") !== null`);
    await this.page.key("Enter");
    await this.until(`document.querySelector(".kit-results") === null`);
    await this.page.settle();
  }

  /** 指令要和直接問 Rust 的完全相同。 */
  async becomes(kind: "villager" | "spawner", value: Villager | Spawner, version = "26.4.1", options = OPTIONS): Promise<string> {
    const { built, errors } = await this.invoke<EntityPreview>(`preview_${kind}`, { value, version, options });
    expect(errors).toEqual([]);
    await this.until(`${this.input("指令")}.value === ${q(built!.command)}`).catch(async () => expect(await this.command()).toBe(built!.command));
    return built!.command;
  }

  /** 看得到的東西都在視窗裡，左右兩側和中央沒有互相蓋住。 */
  async fits(): Promise<void> {
    const layout = await this.page.eval<{ parts: [number, number][]; out: string[]; width: number }>(`(() => {
      const screen = ${this.seen(".kit-screen")}[0];
      const box = (name) => { const r = screen.querySelector(name).getBoundingClientRect(); return [Math.round(r.left), Math.round(r.right)]; };
      const out = [...screen.querySelectorAll("button, input")].filter((n) => n.offsetParent).filter((n) => { const r = n.getBoundingClientRect(); return r.left < -1 || r.right > innerWidth + 1; });
      return { parts: [".kit-at-left", ".kit-deck", ".kit-at-right"].map(box), out: out.map((n) => n.textContent || n.ariaLabel), width: innerWidth };
    })()`);
    expect(layout.out).toEqual([]);
    const [left, deck, right] = layout.parts;
    expect([left[1] <= deck[0], deck[1] <= right[0], right[1] <= layout.width]).toEqual([true, true, true]);
  }
}

describe.each([["builtin", "找不到遊戲"], ["vanilla", "假遊戲"]])("%s 風格（%s）", (theme) => {
  const vanilla = theme === "vanilla";
  const name = (id: string, known: string) => (vanilla ? known : id);
  let app: Browser;
  let screen: Entities;
  beforeAll(async () => {
    app = await openApp(made.exe, { ANVILKIT_MINECRAFT: vanilla ? made.game : made.empty });
    screen = Object.assign(new Entities(app.page), await Screen.open(app.page));
  });
  afterAll(async () => {
    const errors = app?.page.errors;
    await app?.stop();
    expect(errors).toEqual([]);
  });

  const start = async (kind: string) => {
    while (await screen.page.eval(`document.querySelector("dialog") !== null`)) await screen.page.key("Escape");
    await screen.choose("產生：", kind);
    await screen.click(screen.button("重置"));
    if (await screen.page.eval(`document.querySelector("dialog") !== null`)) await screen.click(screen.button("清除"));
    await screen.until(`${screen.input("指令")}.value !== ""`);
  };

  describe("村民商人", () => {
    beforeEach(() => start("村民商人"));

    test("從頭做一個商人：每一步的指令都和 Rust 算的相同，匯入後不變", async () => {
      await screen.becomes("villager", { profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }] });
      await screen.fill("名稱", "自編的店");
      await screen.choose("職業：", name("cleric", "測試牧師"));
      await screen.choose("外觀：", "雪地");
      await screen.choose("等級：", "5（最高）");
      await screen.click(`${screen.seen("label")}.find((l) => l.textContent === "不會動")`);
      await screen.fill("數量", "12");
      const value: Villager = {
        name: { text: "自編的店" }, profession: "cleric", biome: "snow", level: 5, no_ai: true,
        trades: [{ buy: { id: "emerald", count: 12 }, sell: { id: "bread" } }],
      };
      await screen.becomes("villager", value);

      await screen.click(screen.button("新增交易"));
      await screen.until(`document.activeElement === ${screen.input("物品")}`);
      // 焦點馬上就移過去，錯誤要等 Rust 回答；指令清掉時，訊息也一起換好了。
      await screen.until(`${screen.input("指令")}.value === ""`);
      expect(await screen.said()).toContain("第 2 筆交易的商品：還沒選物品");
      await screen.find("物品", "diamond_sword");
      await screen.fill("最多次數", "3");
      value.trades!.push({ buy: { id: "emerald" }, sell: { id: "diamond_sword" }, max_uses: 3 });
      await screen.becomes("villager", value);

      // 借用物品畫面加上名稱和附魔。
      await screen.click(screen.button("名稱、附魔等設定"));
      await screen.until(`${screen.button("完成")} !== undefined`);
      await screen.fill("名稱", "自編之劍");
      await screen.click(screen.enchantment(name("sharpness", "測試鋒利")));
      await screen.click(screen.button("套用"));
      await screen.shot(`${theme}-商人-物品`);
      await screen.click(screen.button("完成"));
      value.trades![1].sell = { id: "diamond_sword", custom_name: { text: "自編之劍" }, enchantments: { sharpness: 5 } };
      const command = await screen.becomes("villager", value);
      await screen.until(`document.activeElement.textContent === "名稱、附魔等設定"`);
      expect(await screen.said()).toContain("指令方塊");
      await screen.shot(`${theme}-商人`);

      await screen.click(screen.button("複製指令"));
      await screen.until(`window.copied.at(-1) === ${q(command)}`);
      await screen.click(screen.button("重置"));
      await screen.click(screen.button("清除"));
      await screen.becomes("villager", { profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }] });
      await screen.page.eval(`${screen.seen(".kit-flyout-arrow")}[0].click()`);
      await screen.click(screen.button("匯入指令"));
      await screen.fill("指令", command);
      await screen.click(screen.button("匯入"));
      await screen.until(`${screen.input("指令")}.value === ${q(command)}`);
      expect(await screen.page.eval(`${screen.input("名稱")}.value`)).toBe("自編的店");
    });

    test("讀不懂的指令標出位置", async () => {
      await screen.page.eval(`${screen.seen(".kit-flyout-arrow")}[0].click()`);
      await screen.click(screen.button("匯入指令"));
      const bad = `/summon villager ~ ~ ~ {VillagerData:{profession:"farmar"}}`;
      await screen.fill("指令", bad);
      await screen.click(screen.button("匯入"));
      await screen.until(`document.querySelector("dialog .kit-error") !== null`);
      expect(await screen.said()).toContain("是不是「farmer」");
      expect(await screen.page.eval(`document.activeElement.selectionStart`)).toBe(bad.indexOf(`"farmar"`));
    });

    test("只用鍵盤也能新增一筆交易", async () => {
      await screen.page.eval(`${screen.button("新增交易")}.focus()`);
      await screen.page.key("Enter");
      await screen.until(`document.activeElement === ${screen.input("物品")}`);
      await screen.page.type("stone");
      await screen.until(`document.querySelector(".kit-results [role=option]") !== null`);
      await screen.page.key("Enter");
      await screen.becomes("villager", { profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }, { buy: { id: "emerald" }, sell: { id: "stone" } }] });
    });
  });

  describe("生怪磚", () => {
    beforeEach(() => start("生怪磚"));

    test("從頭做一個生怪磚：條件、兩種生物、裝備與效果", async () => {
      await screen.becomes("spawner", { mobs: [{ id: "zombie" }] });
      await screen.fill("最短間隔", "2");
      await screen.fill("最長間隔", "5");
      await screen.fill("玩家距離", "-1");
      await screen.choose("亮度與地形：", "不限");
      const value: Spawner = { mobs: [{ id: "zombie" }], min_delay: 40, max_delay: 100, player_range: -1, light: {} };
      await screen.becomes("spawner", value);

      await screen.click(screen.button("新增生物"));
      await screen.until(`document.activeElement === ${screen.input("生物")}`);
      await screen.find("生物", "skeleton");
      await screen.fill("機率（比重）", "3");
      await screen.fill("血量", "40");
      const guard = { id: "skeleton", weight: 3, health: 40 } as Spawner["mobs"][0];
      value.mobs.push(guard);
      await screen.becomes("spawner", value);
      expect(await screen.said()).toContain(`「${name("skeleton", "測試骷髏")}」會空手`);
      await screen.click(screen.starts("主手拿"));
      guard.equipment = { mainhand: { id: "bow" } };
      await screen.becomes("spawner", value);

      await screen.click(screen.slot("頭"));
      await screen.find("物品", "iron_helmet");
      await screen.fill("死亡時掉落的機率", "0");
      await screen.click(screen.button("套用"));
      guard.equipment.head = { id: "iron_helmet" };
      guard.drop_chances = { head: 0 };
      await screen.becomes("spawner", value);

      await screen.click(screen.button("新增效果"));
      await screen.fill("等級", "2");
      await screen.click(screen.button("套用"));
      guard.effects = [{ id: "speed", level: 2 }];
      await screen.becomes("spawner", value);
      await screen.shot(`${theme}-生怪磚`);
      expect(await screen.page.eval(`${screen.seen(".kit-deck .kit-entry")}.map((b) => b.querySelectorAll(".t")[1].textContent)`)).toEqual(["25%", "75%"]);
    });

    test("給予的生怪磚提醒要由管理員放置", async () => {
      expect(await screen.said()).toBe("");
      await screen.choose("輸出：", "給予生怪磚");
      await screen.until(`${screen.input("指令")}.value.startsWith("/give @p spawner[")`);
      expect(await screen.said()).toContain("管理員");
      await screen.choose("輸出：", "放置指令");
      await screen.until(`${screen.input("指令")}.value.startsWith("/setblock ")`);
    });
  });

  test("最小的視窗：兩個畫面都沒有超出去，也沒有互相蓋住", async () => {
    const zoom = await screen.page.eval<number>("devicePixelRatio");
    const [width, height] = [Math.ceil(960 / zoom), Math.ceil(540 / zoom)];
    await screen.page.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 0, mobile: false });
    await screen.until(`innerWidth === ${width} && innerHeight === ${height}`);
    for (const kind of ["村民商人", "生怪磚"]) {
      await start(kind);
      await screen.fits();
      await screen.shot(`${theme}-${kind}-最小`);
    }
  });
});

test("存檔、關掉程式、重新開啟：商人和生怪磚都和存檔前相同，存好的劍可以放進交易和主手", async () => {
  const home = join(made.empty, "存檔的家");
  mkdirSync(home);
  const start = async () => {
    const app = await openApp(made.exe, { ANVILKIT_MINECRAFT: made.game }, home);
    return { app, screen: Object.assign(new Entities(app.page), await Screen.open(app.page)) as Entities };
  };
  let { app, screen } = await start();
  const before: Record<string, string> = {};
  const sword = { id: "iron_sword", custom_name: { text: "自編之劍" } };
  try {
    await screen.fill("名稱", "自編之劍");
    await screen.fill("數量", "64");
    await screen.until(`${screen.input("指令")}.value.endsWith("64")`);
    await screen.save("劍");

    await screen.choose("產生：", "村民商人");
    // 交易清單畫好之後，按鈕才會停在最後的位置。
    await screen.until(`${screen.input("指令")}.value.startsWith("/summon villager")`);
    await screen.click(screen.button("新增交易"));
    await screen.until(`document.activeElement === ${screen.input("物品")}`);
    await screen.click(screen.button("從存檔選"));
    // 清單讀好之前不能按。
    await screen.until(`${screen.button("放進去")}?.disabled === false`);
    await screen.click(screen.button("放進去"));
    await screen.becomes("villager", { profession: "farmer", trades: [{ buy: { id: "emerald" }, sell: { id: "bread" } }, { buy: { id: "emerald" }, sell: { ...sword, count: 64 } }] });
    await screen.choose("輸出：", "給予生怪蛋");
    await screen.until(`${screen.input("指令")}.value.startsWith("/give ")`);
    before.village = await screen.command();
    await screen.save("老王的店");

    await screen.choose("產生：", "生怪磚");
    await screen.until(`${screen.input("指令")}.value.startsWith("/setblock")`);
    await screen.choose("亮度與地形：", "不限");
    await screen.click(screen.slot("主手"));
    await screen.click(screen.button("從存檔選"));
    // 清單讀好之前不能按。
    await screen.until(`${screen.button("放進去")}?.disabled === false`);
    await screen.click(screen.button("放進去"));
    await screen.shot("存檔-裝備");
    await screen.click(screen.button("套用"));
    before.spawner = await screen.becomes("spawner", { mobs: [{ id: "zombie", equipment: { mainhand: sword } }], light: {} });
    await screen.save("牧場");
    expect(app.page.errors).toEqual([]);
  } finally {
    await app.close();
  }

  ({ app, screen } = await start());
  try {
    await screen.choose("產生：", "村民商人");
    await screen.openSave("老王的店");
    await screen.until(`${screen.input("指令")}.value === ${q(before.village)}`);
    await screen.choose("產生：", "生怪磚");
    await screen.openSave("牧場");
    await screen.until(`${screen.input("指令")}.value === ${q(before.spawner)}`);
    expect(app.page.errors).toEqual([]);
  } finally {
    await app.stop();
  }
});
