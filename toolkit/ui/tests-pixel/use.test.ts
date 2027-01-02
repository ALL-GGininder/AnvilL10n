// 計畫 S1：只用鍵盤可以操作每個元件，焦點看得見，文字對比 4.5 以上。在真的瀏覽器裡測。
import { PNG } from "pngjs";
import { afterAll, beforeAll, describe, expect, inject, test } from "vitest";
import { type Browser, type Page, openEdge } from "./browser";
import { sleep } from "./screen";

const { url, kinds } = inject("gallery");
/** 假遊戲的材質是雜訊，量對比沒有意義。 */
const styles = kinds.filter((kind) => kind !== "fake");

type Rect = { x: number; y: number; width: number; height: number };
const luminance = (rgb: ArrayLike<number>) => {
  const [r, g, b] = [0, 1, 2].map((i) => (rgb[i] / 255 <= 0.04045 ? rgb[i] / 255 / 12.92 : ((rgb[i] / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: number, b: number) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);

/** 矩形裡每個像素的位置。 */
function* pixels(image: PNG, rect: Rect): Generator<number> {
  for (let y = Math.max(0, Math.floor(rect.y)); y < Math.min(image.height, rect.y + rect.height); y++) {
    for (let x = Math.max(0, Math.floor(rect.x)); x < Math.min(image.width, rect.x + rect.width); x++) yield (y * image.width + x) * 4;
  }
}

let edge: Browser;
let page: Page;
beforeAll(async () => {
  edge = await openEdge(1.25);
  page = edge.page;
});
afterAll(() => edge.stop());

/** 目前有焦點的元素：名稱和它在畫面上的位置（實體像素）。 */
const focused = () => page.eval<{ name: string; index: number; rect: Rect } | null>(`(() => {
  const node = document.activeElement;
  if (!node || node === document.body) return null;
  const shown = node.closest(".kit-text, .kit-slider, .kit-checkbox") ?? node;
  const { x, y, width, height } = shown.getBoundingClientRect();
  const d = devicePixelRatio;
  return { name: node.tagName + " " + (node.ariaLabel || node.textContent || node.className).slice(0, 20), index: [...document.querySelectorAll("*")].indexOf(node),
    rect: { x: x * d, y: y * d, width: width * d, height: height * d } };
})()`);
const blur = () => page.eval("document.activeElement.blur()").then(() => page.settle());

describe.each(kinds)("%s", (kind) => {
  test("Tab 走得到每個可以操作的元件，而且看得出焦點在哪裡", async () => {
    await page.open(`${url}?theme=${kind}&page=sheet`, 1280, 1000);
    // 每組單選、頁籤只占一個停留點，其他成員的 tabindex 是 -1，用方向鍵走。
    const expected = await page.eval<number[]>(`(() => {
      const all = [...document.querySelectorAll("*")];
      return all.flatMap((node, i) => (node.matches("button, input, textarea, [tabindex]") && node.tabIndex >= 0 && !node.disabled && node.checkVisibility() ? [i] : []));
    })()`);
    expect(expected.length).toBeGreaterThan(25);
    const visited = new Set<number>();
    const weak: string[] = [];
    for (let i = 0; i < expected.length; i++) {
      await page.key("Tab");
      const now = await focused();
      if (!now) break;
      visited.add(now.index);
      const on = await page.screenshot();
      await blur();
      const off = await page.screenshot();
      // 下一次 Tab 從同一個元素繼續。
      await page.eval(`document.querySelectorAll("*")[${now.index}].focus({ focusVisible: true })`);
      // 焦點框畫在元件外面一點點。假遊戲的材質是雜訊，只要求看得出不同。
      const area = { x: now.rect.x - 6, y: now.rect.y - 6, width: now.rect.width + 12, height: now.rect.height + 12 };
      const enough = kind === "fake" ? 1.5 : 2;
      let changed = 0;
      for (const at of pixels(on, area)) if (contrast(luminance(on.data.subarray(at)), luminance(off.data.subarray(at))) >= enough) changed++;
      // 相當於沿著元件畫一圈 1 個 GUI 像素（2 個實體像素）的框的一半以上。
      if (changed < now.rect.width + now.rect.height) weak.push(`${now.name}：只有 ${changed} 個像素變了，元件大小 ${Math.round(now.rect.width)}×${Math.round(now.rect.height)}`);
    }
    expect(expected.filter((i) => !visited.has(i)), "Tab 走不到的元素").toEqual([]);
    expect(weak).toEqual([]);
  });
});

describe("只用鍵盤操作", () => {
  const open = (name: string) => page.open(`${url}?theme=builtin&page=${name}`);
  const focus = (selector: string) => page.eval(`document.querySelector(${JSON.stringify(selector)}).focus()`);

  test("滑桿、開關、選單", async () => {
    await open("items");
    const slider = () => page.eval<string>(`document.querySelector(".kit-slider .t").textContent`);
    await focus(".kit-slider input");
    await page.key("ArrowRight");
    expect(await slider()).toBe("攻擊傷害：7.5");
    await page.key("End");
    expect(await slider()).toBe("攻擊傷害：20");
    await page.key("3");
    await page.type("5");
    await page.key("Enter");
    expect(await slider()).toBe("攻擊傷害：35");

    await focus(".kit-checkbox input");
    await page.key(" ");
    expect(await page.eval("document.activeElement.checked")).toBe(true);

    await focus(".kit-dropdown");
    await page.key("Enter");
    await page.key("ArrowDown");
    await page.key("Enter");
    expect(await page.eval(`document.querySelector(".kit-dropdown").textContent`)).toBe("指令版本：26.3");
  });

  test("彈窗開著時焦點不會跑出去，Esc 關閉", async () => {
    await open("dialog");
    for (let i = 0; i < 8; i++) {
      await page.key("Tab");
      // 走到底時焦點會先回到網頁外框（body），但不能到彈窗後面的元件。
      expect(await page.eval(`document.activeElement === document.body || document.activeElement.closest("dialog") !== null`)).toBe(true);
    }
    await page.key("Escape");
    expect(await page.eval(`document.querySelector("dialog")`)).toBeNull();
  });

  test("譯文表格：選列、修改、存檔、翻頁，用輸入法打字也看得到", async () => {
    await open("table");
    await focus("[role=grid]");
    const selected = () => page.eval<string>(`document.querySelector("[role=row][aria-selected=true]").id`);
    await page.key("ArrowDown");
    await page.key("Enter");
    await page.send("Input.imeSetComposition", { text: "ㄍㄞˇ", selectionStart: 3, selectionEnd: 3 });
    await page.settle();
    expect(await page.eval("document.activeElement.value")).toContain("ㄍㄞˇ");
    await page.type("改");
    await page.key("Enter");
    expect(await selected()).toBe("kit-row-2");
    expect(await page.eval(`document.querySelector("#kit-row-1").textContent`)).toContain("現烤麵包，一條兩顆綠寶石改");
    await page.key("End");
    expect(await selected()).toBe("kit-row-823");
    expect(page.errors).toEqual([]);
    const inside = await page.eval(`(() => {
      const [row, list] = ["#kit-row-823", "[role=grid]"].map((s) => document.querySelector(s).getBoundingClientRect());
      return row.top >= list.top - 1 && row.bottom <= list.bottom + 1;
    })()`);
    expect(inside, "選取的列要完整看得到").toBe(true);
    expect(await page.eval(`document.querySelectorAll("[role=row]").length`)).toBeLessThan(80);
  });

  test("譯文表格：選取的那一列左邊有白色長條，用滑鼠點或鍵盤走都看得到", async () => {
    await open("table");
    /** 選取的列、它的下一列，最左邊 3 個 GUI 像素裡白色占多少。 */
    const white = async () => {
      const { rows, g } = await page.eval<{ rows: Rect[]; g: number }>(`(() => {
        const on = document.querySelector("[role=row][aria-selected=true]"), d = devicePixelRatio;
        const g = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--g")) || 2;
        return { g: g * d, rows: [on, on.nextElementSibling].map((row) => { const { x, y, width, height } = row.getBoundingClientRect(); return { x: x * d, y: y * d, width: width * d, height: height * d }; }) };
      })()`);
      const shot = await page.screenshot();
      return rows.map(({ x, y, height }) => {
        // 四邊各留 1 個 GUI 像素：鍵盤的焦點框和分隔線畫在那裡。
        const at = [...pixels(shot, { x: x + g, y: y + 2 * g, width: 2 * g - 1, height: height - 4 * g })];
        return at.filter((i) => luminance(shot.data.subarray(i)) > 0.9).length / at.length;
      });
    };
    await page.eval(`document.querySelector("#kit-row-2 .kit-cell").click()`);
    await blur();
    const [mouse, other] = await white();
    expect([mouse > 0.95, other < 0.05], `滑鼠：選取 ${mouse}，下一列 ${other}`).toEqual([true, true]);
    await focus("[role=grid]");
    await page.key("ArrowDown");
    await page.settle();
    const [keyboard, next] = await white();
    expect([keyboard > 0.95, next < 0.05], `鍵盤：選取 ${keyboard}，下一列 ${next}`).toEqual([true, true]);
    expect(await page.eval(`getComputedStyle(document.querySelector("[role=row][aria-selected=true]")).boxShadow.match(/inset/g).length`), "焦點框要留著").toBe(2);
  });

  // 長短不一的資料，元件放在 window.t。
  const make = (count: number) => page.eval(`(() => {
    const rows = Array.from({ length: ${count} }, (_, i) => ({ id: "r" + i, where: "告示牌", text: "Text " + i + (i % 3 ? "" : " some longer words that need several lines".repeat(8)), translation: "譯文 " + i }));
    Object.assign(window, { src: { rows }, edits: [] });
    window.t = kit.translationTable({ label: "譯文", count: rows.length, row: (i) => src.rows[i], onEdit: (...edit) => edits.push(edit) });
    window.list = t.querySelector("[role=grid]");
    window.spot = (id) => {
      const top = list.getBoundingClientRect().top, bottom = list.getBoundingClientRect().bottom;
      const shown = [...list.querySelectorAll("[role=row]")].filter((r) => r.getBoundingClientRect().bottom > top + 1 && r.getBoundingClientRect().top < bottom - 1);
      const row = id === undefined ? shown[0] : shown.find((r) => r.children[1].textContent.split(" ")[1] === String(id));
      return row ? { id: Number(row.children[1].textContent.split(" ")[1]), top: row.getBoundingClientRect().top - top } : null;
    };
    document.querySelector("#app").replaceChildren(t);
  })()`);
  type Spot = { id: number; top: number } | null;
  const spot = (id?: number) => page.eval<Spot>(`spot(${id ?? ""})`);
  const scroll = (times: number) => page.eval(`(async () => { for (let i = 0; i < ${times}; i++) { list.scrollTop += 300; await new Promise(requestAnimationFrame); } })()`);
  const settle = async () => { for (let i = 0; i < 4; i++) await page.settle(); };
  /** 同一筆還在同一個位置，容許一個像素的進位。 */
  const stays = (now: Spot, before: Spot) => {
    expect(now?.id).toBe(before!.id);
    expect(Math.abs(now!.top - before!.top)).toBeLessThanOrEqual(1);
  };

  test("譯文表格：重新整理時，正在看的內容留在原處", async () => {
    await open("text");
    await make(824);
    await settle();
    await scroll(60);
    await settle();
    const before = await spot();
    expect(before!.id).toBeGreaterThan(100);
    for (let i = 0; i < 5; i++) {
      await page.eval("t.refresh()");
      await settle();
      stays(await spot(), before);
    }
    // 前面少了 50 筆、多了 3 筆。
    await page.eval(`src.rows.splice(10, 50); src.rows.unshift(...["a", "b", "c"].map((id) => ({ id, where: "書本", text: "Text -1", translation: "" }))); t.refresh(src.rows.length)`);
    await settle();
    stays(await spot(), before);
    // 最上面那一筆不見了，看下一筆。
    const next = await spot(before!.id + 1);
    await page.eval(`src.rows = src.rows.filter((row) => row.id !== "r${before!.id}"); t.refresh(src.rows.length)`);
    await settle();
    stays(await spot(next!.id), next);
    // 還能正常往下捲到底。
    // 沒顯示過的列只有估計的高度，所以要捲兩次。
    for (let i = 0; i < 2; i++) {
      await page.eval(`list.scrollTop = list.scrollHeight`);
      await settle();
    }
    expect(await page.eval(`(() => { const row = list.querySelector("[role=row]:nth-last-child(2)"); return [row.children[1].textContent, Math.abs(row.getBoundingClientRect().bottom - list.getBoundingClientRect().bottom) < 2]; })()`)).toEqual(["Text 823", true]);
    expect(page.errors).toEqual([]);
  });

  test("譯文表格：視窗變寬、變窄，或在別的頁籤時重新整理，選取的列都留在原處", async () => {
    await open("text");
    await make(824);
    await settle();
    await page.eval(`(async () => { for (let i = 300; i < 320; i++) { t.select(i); await new Promise(requestAnimationFrame); } })()`);
    await settle();
    const before = await spot(319);
    expect(before).not.toBeNull();
    for (const width of [1300, 1024, 800, 1024]) {
      await page.send("Emulation.setDeviceMetricsOverride", { width, height: 576, deviceScaleFactor: 0, mobile: false });
      await settle();
      stays(await spot(319), before);
    }
    await page.eval(`t.hidden = true`);
    await settle();
    await page.eval(`src.rows.splice(0, 20); t.refresh(src.rows.length)`);
    await settle();
    await page.eval(`t.hidden = false`);
    await settle();
    stays(await spot(319), before);
  });

  test("譯文表格：用注音選字時重新整理，選字不中斷，輸入框不移動", async () => {
    await open("text");
    await make(200);
    await settle();
    await page.eval(`t.select(100); t.edit()`);
    await settle();
    await page.send("Input.imeSetComposition", { text: "ㄍㄞ", selectionStart: 2, selectionEnd: 2 });
    await settle();
    const before = await spot(100);
    await page.eval(`src.rows.splice(0, 30); t.refresh(170)`);
    await settle();
    stays(await spot(100), before);
    await page.type("改");
    expect(await page.eval("document.activeElement.value")).toBe("譯文 100改");
    await page.key("Enter");
    expect(await page.eval("[edits, t.selected]")).toEqual([[["r100", "譯文 100改", null]], 71]);
  });

  test("譯文表格：一次打很多行，編輯框不會自己關掉；做完看得到剛才那一列", async () => {
    await open("text");
    await make(200);
    await settle();
    await page.eval(`t.select(3); t.edit()`);
    await settle();
    for (let i = 1; i <= 24; i++) {
      await page.type(`第 ${i} 行\n`);
      await settle();
      expect(await page.eval("document.activeElement.tagName"), `第 ${i} 行`).toBe("TEXTAREA");
    }
    expect(await page.eval("[edits.length, document.activeElement.value.split('\\n').length]")).toEqual([0, 25]);
    // 一次貼上很多行也一樣。
    await page.type("很長的一頁\n".repeat(60));
    await settle();
    expect(await page.eval("[edits.length, document.activeElement.value.split('\\n').length]")).toEqual([0, 85]);
    await page.key("Escape");
    await settle();
    const top = await spot(3);
    expect(top, "放棄後看得到這一列").not.toBeNull();
    expect(await page.eval("[edits.length, document.activeElement === list]")).toEqual([0, true]);
    // 自己捲走時才會關閉，並存檔。
    await page.eval(`t.edit()`);
    await page.type("改");
    await scroll(12);
    await settle();
    expect(await page.eval("edits")).toEqual([["r3", "譯文 3改", null]]);
    expect(page.errors).toEqual([]);
  });

  test("選項很多的選單只捲動裡面，字都在畫框裡，也不超出視窗", async () => {
    await open("text");
    const many = `Array.from({ length: 60 }, (_, i) => ({ value: String(i), label: "選項 " + i, note: "option_" + i }))`;
    await page.eval(`(() => { const box = kit.dialog({ title: "很多選項", body: [kit.field("選一個", kit.dropdown(${many}, "0", () => {}))], actions: [kit.button("取消", () => box.close())] }); })()`);
    await settle();
    await page.eval(`document.querySelector("dialog .kit-dropdown").click()`);
    for (const key of ["End", "PageUp", "Home"]) {
      await page.key(key);
      await settle();
      expect(await page.eval(`(() => {
        const [frame, on] = [".kit-popup", ".kit-popup .kit-on"].map((s) => document.querySelector(s).getBoundingClientRect());
        const outer = document.querySelector(".kit-popup");
        return [outer.scrollTop, outer.scrollHeight <= outer.clientHeight + 1, frame.top >= 0 && frame.bottom <= innerHeight, on.top >= frame.top && on.bottom <= frame.bottom];
      })()`), key).toEqual([0, true, true, true]);
    }
    await page.key("Escape");
    await page.key("Escape");
  });

  test("主控台：藏著時有新內容，回來後在最下面，而且繼續跟著；自己往上捲就不跟", async () => {
    await open("text");
    await page.eval(`(() => {
      window.log = kit.logView("主控台");
      log.style.height = "200px";
      window.say = (count) => log.addLines(Array.from({ length: count }, (_, at) => ({ text: "第 " + at + " 行", tone: "normal" })));
      window.end = () => log.scrollHeight - log.scrollTop - log.clientHeight < 8;
      window.holder = document.createElement("div");
      holder.append(log);
      document.body.replaceChildren(holder);
      say(100);
    })()`);
    await settle();
    expect(await page.eval<boolean>("end() && log.scrollTop > 0")).toBe(true);
    await page.eval("holder.hidden = true; say(100)");
    await settle();
    await page.eval("holder.hidden = false");
    await settle();
    expect(await page.eval<boolean>("end()")).toBe(true);
    await page.eval("say(100)");
    await settle();
    expect(await page.eval<boolean>("end()")).toBe(true);
    await page.eval("log.scrollTop = 50");
    await settle();
    await page.eval("say(100)");
    await settle();
    expect(await page.eval<number>("Math.round(log.scrollTop)")).toBe(50);
  });

  test("彈窗的內容很長時只捲動中間，字和按鈕都在框裡", async () => {
    await open("text");
    await page.eval(`(() => { const box = kit.dialog({ title: "很長", body: [kit.message("error", "很長的說明，有很多行。\\n".repeat(80)), kit.textField("", () => {}, { label: "欄位" })], actions: [kit.button("取消", () => {}), kit.button("關閉", () => box.close())] }); })()`);
    await settle();
    const measure = () => page.eval<boolean[]>(`(() => {
      const [box, body, last, title] = [".kit-dialog-box", ".kit-dialog-body", ".kit-actions", ".kit-dialog-box > .kit-row"].map((s) => document.querySelector(s).getBoundingClientRect());
      return [box.top >= 0 && box.bottom <= innerHeight, last.bottom <= box.bottom, body.bottom <= last.top + 1, title.bottom <= body.top + 1, document.querySelector(".kit-dialog-box").scrollTop === 0];
    })()`);
    expect(await measure()).toEqual([true, true, true, true, true]);
    await page.eval(`document.querySelector(".kit-dialog-body").scrollTop = 1e6`);
    await settle();
    expect(await measure()).toEqual([true, true, true, true, true]);
    await page.key("Escape");
  });

  test("選色器：用 Tab 離開就關閉", async () => {
    await open("text");
    await page.eval(`document.querySelector("#app").replaceChildren(kit.colorButton("顏色", "gold", () => {}), kit.button("後面", () => {}))`);
    await focus(".kit-color");
    await page.key("Enter");
    expect(await page.eval(`document.activeElement.ariaLabel`)).toBe("金色");
    let where = "";
    for (let i = 0; i < 8 && where !== "後面"; i++) {
      await page.key("Tab");
      where = await page.eval<string>("document.activeElement.textContent");
    }
    expect([where, await page.eval(`document.querySelector(".kit-popup")`)]).toEqual(["後面", null]);
  });

  /** 彈出選單的外框、可以捲動的內層，和指定元素的位置（CSS 像素）。 */
  const popupAt = (selector: string) => page.eval<{ box: Rect; body: Rect; item: Rect; moved: number; hidden: number; wide: number; tall: number }>(`(() => {
    const at = (node) => { const { x, y, width, height } = node.getBoundingClientRect(); return { x, y, width, height }; };
    const box = document.querySelector(".kit-popup");
    const body = box.querySelector(".kit-menu-body, [role=listbox]") ?? box;
    return { box: at(box), body: at(body), item: at(box.querySelector(${JSON.stringify(selector)})), moved: box.scrollTop,
      hidden: box.scrollHeight - box.clientHeight, wide: body.scrollWidth - body.clientWidth, tall: innerHeight };
  })()`);
  const inside = (inner: Rect, outer: Rect) => inner.y >= outer.y - 0.5 && inner.y + inner.height <= outer.y + outer.height + 0.5
    && inner.x >= outer.x - 0.5 && inner.x + inner.width <= outer.x + outer.width + 0.5;

  test("下拉選單：選項很多時外框不動，捲到底仍然包住清單，最長的選項沒有被切到", async () => {
    await page.open(`${url}?theme=builtin&page=text`, 960, 540);
    await page.eval(`document.querySelector("#app").replaceChildren(kit.dropdown([...Array(40).keys()].map((n) => (
      { value: String(n), label: n === 20 ? "這是所有選項裡面最長的一個選項" : "選項 " + n, note: n === 20 ? "已驗證" : undefined })), "0", () => {}, "版本："))`);
    await focus(".kit-dropdown");
    await page.key("Enter");
    for (const [key, row] of [["Home", 1], ["End", 40]] as const) {
      await page.key(key);
      await page.settle();
      const { box, body, item, moved, hidden, wide, tall } = await popupAt(`[role=option]:nth-child(${row})`);
      expect([moved, hidden, wide], "外框捲動、外框裝不下、選項被切到").toEqual([0, 0, 0]);
      expect([box.y >= 0, box.y + box.height <= tall, inside(body, box), inside(item, body)], key).toEqual([true, true, true, true]);
    }
    // 捲到中間：上下都還有選項時，字不能畫到外框和它的留白上。
    await page.eval(`(() => { const body = document.querySelector(".kit-menu-body"); body.scrollTop = body.scrollHeight / 2 + 5; })()`);
    await page.settle();
    const edges = await page.eval<number[]>(`(() => {
      const box = document.querySelector(".kit-popup"), body = box.querySelector(".kit-menu-body");
      const outer = box.getBoundingClientRect(), inner = body.getBoundingClientRect(), pad = getComputedStyle(box);
      return [inner.top - outer.top - parseFloat(pad.paddingTop), outer.bottom - inner.bottom - parseFloat(pad.paddingBottom)];
    })()`);
    expect(edges.every((gap) => gap >= -0.5), `清單超出留白：${edges}`).toBe(true);
    await page.key("Escape");
  });

  test("選色器：視窗很矮時只捲動裡面，第一格的焦點框四邊都看得到", async () => {
    await page.open(`${url}?theme=builtin&page=text`, 960, 540);
    await page.eval(`document.querySelector("#app").replaceChildren(kit.colorButton("顏色", undefined, () => {},
      () => ["粗體", "斜體", "底線", "刪除線"].flatMap((name) => [1, 2, 3, 4].map((n) => kit.checkbox(name + n, false, () => {})))))`);
    await focus(".kit-color");
    await page.key("Enter");
    await page.settle();
    const { box, body, item, moved, hidden, wide } = await popupAt("[role=radio]");
    expect([moved, hidden, wide]).toEqual([0, 0, 0]);
    expect(inside(body, box)).toBe(true);
    // 焦點框往外畫 2 個 GUI 像素。
    const g = await page.eval<number>(`parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--g")) || 2`);
    expect(inside({ x: item.x - 2 * g, y: item.y - 2 * g, width: item.width + 4 * g, height: item.height + 4 * g }, body)).toBe(true);
    await page.key("Escape");
  });

  test("搜尋：視窗很矮時只捲動結果，下面的說明仍然看得到", async () => {
    await page.open(`${url}?theme=builtin&page=text`, 960, 540);
    await page.eval(`document.querySelector("#app").replaceChildren(kit.searchField("", { label: "搜尋", onPick: () => {}, search: async () => (
      { hits: [...Array(40).keys()].map((n) => ({ value: String(n), label: "結果 " + n })), message: "共 120 個，只列出前 40 個。請多打幾個字，才能找到其他的。" }) }))`);
    // 輸入框放低一點，上下都放不下全部的結果。
    await page.eval(`document.querySelector("#app").style.paddingTop = "200px"`);
    await focus("input");
    await page.type("a");
    await page.settle();
    const { box, body, item, hidden } = await popupAt(".kit-results-note");
    const g = await page.eval<number>(`parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--g")) || 2`);
    expect(body.height, "清單沒有被壓縮，測不到").toBeLessThan(184 * g - 1);
    expect([hidden, inside(body, box), inside(item, box)]).toEqual([0, true, true]);
    await page.key("Escape");
  });

  test("拖曳附魔到物品上", async () => {
    await open("items");
    const [from, to] = await page.eval<{ x: number; y: number }[]>(`[".kit-enchant", ".kit-drop"].map((s) => {
      const { x, y, width, height } = document.querySelector(s).getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2 };
    })`);
    await page.mouse("mousePressed", from.x, from.y);
    for (const part of [0.3, 0.7, 1]) await page.mouse("mouseMoved", from.x + (to.x - from.x) * part, from.y + (to.y - from.y) * part);
    expect(await page.eval(`document.querySelector(".kit-drop").classList.contains("kit-over")`)).toBe(true);
    await page.mouse("mouseReleased", to.x, to.y);
    await page.settle();
    expect(await page.eval(`document.querySelector(".kit-toast")?.textContent`)).toBe("已加上附魔鋒利");
  });
});

test("伺服器和世界的名稱很長時會換行，不會把按鈕擠出畫面", async () => {
  await page.open(`${url}?theme=builtin&page=text`, 1200, 675);
  // 主程式由這裡的假回答扮演。
  await page.eval(`(async () => {
    const name = "很長的伺服器名稱".repeat(8).slice(0, 60);
    const card = { id: "a", name, version: "1.21.11", core: "vanilla", condition: "stopped", status: null, problem: null };
    const worlds = [["world", true], [name, false]].map(([name, active]) => ({ name, active, fresh: true, level: null, problem: null }));
    const answers = { server_list: [card], server_check: [], server_events: { events: [], last: "" }, server_worlds: worlds };
    window.__TAURI_INTERNALS__ = { invoke: async (name) => answers[name] ?? null, transformCallback: () => 0 };
    const { servers } = await import("/src/tools/servers/index.ts");
    app.replaceChildren(kit.tabs([servers]));
  })()`);
  const click = async (words: string) => {
    await expect.poll(() => page.eval(`(() => { const found = [...document.querySelectorAll("button")].filter((node) => node.textContent.startsWith("${words}")).at(-1); found?.click(); return !!found; })()`)).toBe(true);
    await page.settle();
  };
  /** 最後一顆這個名稱的按鈕，中間按不按得到。 */
  const reachable = (words: string) => page.eval<boolean>(`(() => {
    const node = [...document.querySelectorAll("button")].filter((node) => node.textContent === "${words}").at(-1);
    if (!node) return false;
    const { x, y, width, height } = node.getBoundingClientRect();
    return node.contains(document.elementFromPoint(x + width / 2, y + height / 2));
  })()`);
  await click("很長");
  await expect.poll(() => reachable("啟動")).toBe(true);
  await click("世界");
  await expect.poll(() => reachable("切換過去")).toBe(true);
  expect(await reachable("刪除")).toBe(true);
  await click("刪除");
  expect(await page.eval(`document.querySelector("dialog .kit-row .t").getBoundingClientRect().right <= document.querySelector(".kit-dialog-box").getBoundingClientRect().right`)).toBe(true);
});

test("記下很多要在下次啟動後套用的玩家時，還能繼續加人，清單也看得到", async () => {
  await page.open(`${url}?theme=builtin&page=text`, 1200, 675);
  await page.eval(`(async () => {
    const card = { id: "a", name: "甲", version: "1.21.11", core: "vanilla", condition: "stopped", status: null, problem: null };
    const pending = Array.from({ length: 20 }, (_, at) => ({ act: "allow", name: "Friend" + at }));
    const answers = { server_list: [card], server_check: [], server_events: { events: [], last: "" }, server_players: { allowed: [{ name: "Alex" }], ops: [], banned: [], banned_ips: [], broken: [], pending, whitelist: true } };
    window.__TAURI_INTERNALS__ = { invoke: async (name) => answers[name] ?? null, transformCallback: () => 0 };
    const { servers } = await import("/src/tools/servers/index.ts");
    app.replaceChildren(kit.tabs([servers]));
  })()`);
  for (const words of ["甲", "玩家", "白名單"]) {
    await expect.poll(() => page.eval(`(() => { const node = [...document.querySelectorAll("button")].find((node) => node.textContent.startsWith("${words}")); node?.click(); return !!node; })()`)).toBe(true);
    await sleep(60);
  }
  await page.settle();
  const unreachable = await page.eval<string[]>(`[...document.querySelectorAll("button, input")].filter((node) => node.checkVisibility()).filter((node) => {
    node.scrollIntoView({ block: "center" });
    const { x, y, width, height } = node.getBoundingClientRect();
    const hit = document.elementFromPoint(x + width / 2, y + height / 2);
    return !(node.closest(".kit-text") ?? node).contains(hit);
  }).map((node) => node.textContent || node.ariaLabel)`);
  expect(unreachable).toEqual([]);
});

/** 伺服器裡的檔案、玩家和模組都可能帶著這些字：沒有空白的長字、像 HTML 的、換行、控制字元，以及由右到左的。 */
const STRANGE = [
  `<b class="hacked">${"W".repeat(220)}</b><img src=x onerror="window.hacked=1"><style>*{display:none}</style>&lt;`,
  ...Array.from({ length: 12 }, (_, i) => `第 ${i} 行\t\u0007`), `\u202e${"abc مرحبا ".repeat(20)}`, "很長的說明文字".repeat(40),
].join("\r\n");
test("伺服器的內容像 HTML、很長或有換行時，每一頁都沒有多出元素，按鈕也按得到", async () => {
  await page.open(`${url}?theme=builtin&page=text`, 1200, 675);
  await page.eval(`(async () => {
    const odd = ${JSON.stringify(STRANGE)};
    const level = { data_version: 1, version: odd, name: odd, mode: 0, difficulty: 2, hardcore: false, seed: odd, played: 5 };
    // 名稱最多 60 個字，不能有控制字元，存檔時就會擋下。
    const card = { id: "a", name: [...odd.replace(/[\\u0000-\\u001f]/g, "")].slice(0, 60).join(""), version: "1.21.11", core: "fabric", condition: "stopped", status: null, problem: odd };
    const person = { name: odd, level: 4, bypass: true, reason: odd };
    const answers = {
      server_list: [card], server_check: [{ what: "jar", reason: odd }, { what: "player_file", file: odd, reason: odd }, { what: "world_newer", world: odd, server: "1.21.11" }],
      server_events: { events: [{ time: 1, what: "crashed", detail: odd, mods: [odd] }, { time: 1, what: "act_failed", detail: odd }], last: odd },
      server_worlds: [{ name: "world", active: true, fresh: false, level, problem: null }, { name: odd, active: false, fresh: false, level: null, problem: odd }], server_world_size: 5,
      server_place: { lan: null, port: 25567, allowed: 0, files: odd },
      server_settings: { groups: [{ title: "玩法", fields: [{ key: "motd", name: "說明文字", kind: "text" }, { key: "mode", name: "模式", kind: "choice", choices: [{ value: "a", label: "甲" }] }] }], values: { motd: odd, mode: odd, [odd]: odd, "resource-pack": odd, "resource-pack-prompt": odd }, secrets: [], others: [odd], stamp: "s", running: { motd: "x" + odd },
        memory_mb: 2048, total_mb: 16384, java: odd, awake: "off", restart: false, has_icon: false },
      server_players: { allowed: [person], ops: [person, person], banned: [person], banned_ips: [person], broken: [{ file: "ops.json", index: 0, who: odd, reason: odd }], pending: [{ act: "ban", name: odd, reason: odd, until: null }], whitelist: false },
      server_history: [{ time: 1, act: "ban", who: odd, here: true, problem: odd }],
      server_backups: { plan: { every: "day", number: 1, at: "04:00", keep: 10, folder: null, to: "cloud_folder", cloud_folder: odd }, folder: odd, synced: true, world: odd, core: "fabric", build: null, previous: { version: odd, core: "fabric", build: 5 },
        saved: [{ file: odd, time: 1, world: odd, version: odd, size: 5, manual: true, here: true, there: false, local: odd, cloud: null }] },
      server_packs: { world: odd, enabled: ["file/" + odd, "file/b"], pending: [{ pack: "disable", name: odd }], packs: [{ name: odd, about: odd, fits: false, terrain: true, problem: null }, { name: "b", about: "", fits: true, terrain: false, problem: odd }] },
      server_addons: [{ file: odd, enabled: true, id: odd, name: odd, version: odd, game: odd, client_only: true, missing: [odd, "fabric-api"], problem: odd }],
      server_deaths: [{ time: 1, player: odd, key: "k", args: [], text: odd, say: odd, place: { dimension: odd, x: -30000000, y: -64, z: 30000000 } }],
      server_newer: ["26.4.1"], server_choices: { versions: ["26.4.1", "1.21.11"], memory_mb: 4096, total_mb: 16384, command_blocks: ["1.21.11"], data_versions: { "26.4.1": 5141, "1.21.11": 4671 } }, server_peek: { level, resources: true }, server_icon: new ArrayBuffer(0), pick_path: odd,
    };
    Object.assign(window, { card, answers, hacked: 0 });
    let next = 0;
    const heard = {};
    window.__TAURI_INTERNALS__ = {
      invoke: async (name, args) => {
        if (name === "server_open") {
          const say = (index, message) => heard[args.out.id]({ index, message });
          setTimeout(() => { say(0, { run: "1" }); say(1, { told: { is: "state", ...card.status } }); say(2, { told: { is: "lines", lines: ["info", "warn", "error"].map((level, at) => ({ number: at + 1, level, text: odd })) } }); });
          return 1;
        }
        if (name === "server_rename" || name === "server_create") throw { kind: "failed", message: odd };
        return answers[name] ?? null;
      },
      transformCallback: (one) => { heard[++next] = one; return next; },
    };
    const { servers } = await import("/src/tools/servers/index.ts");
    app.replaceChildren(kit.tabs([servers]));
  })()`);
  const click = async (words: string) => {
    await expect.poll(() => page.eval(`(() => { const found = [...document.querySelectorAll("dialog:last-of-type button, body:not(:has(dialog)) button")].find((node) => node.textContent === ${JSON.stringify(words)} && !node.disabled && node.checkVisibility()); found?.click(); return !!found; })()`), { message: `找不到「${words}」` }).toBe(true);
    await sleep(60);
    await page.settle();
  };
  /** 捲過去之後，中間按不到的按鈕和輸入框，以及被當成 HTML 的東西。 */
  const wrong = () => page.eval<string[]>(`(() => {
    const top = [...document.querySelectorAll("dialog")].at(-1) ?? document;
    const bad = [...top.querySelectorAll("button, input")].filter((node) => node.checkVisibility()).flatMap((node) => {
      node.scrollIntoView({ block: "center", inline: "nearest" });
      const { x, y, width, height, right } = node.getBoundingClientRect();
      const hit = document.elementFromPoint(x + width / 2, y + height / 2);
      const near = node.closest("label, .kit-text") ?? node;
      if (width >= 8 && x >= -1 && right <= innerWidth + 1 && hit && (near.contains(hit) || hit.closest(".kit-toasts"))) return [];
      return ["按不到「" + (node.textContent || node.ariaLabel || node.type).slice(0, 30) + "」" + [x, y, width, height].map(Math.round)];
    });
    if (window.hacked || document.querySelector(".hacked, img[src=x]")) bad.push("變成了元素");
    return bad;
  })()`);
  const found: string[] = [];
  const look = async (where: string) => found.push(...(await wrong()).map((one) => `${where}：${one}`));
  await sleep(100);
  await look("清單");
  await page.eval(`document.querySelector(".kit-entry").click()`);
  await sleep(100);
  await look("總覽");
  await click("改名");
  await look("改名");
  await click("改名");
  await look("失敗的說明");
  await click("知道了");
  await click("取消");
  await click("移除");
  await look("移除");
  await click("取消");
  for (const name of ["設定", "玩家", "白名單", "OP", "封鎖", "封鎖 IP", "紀錄", "備份", "世界", "資料包與資源包", "模組", "死亡紀錄"]) {
    await click(name);
    await look(name);
  }
  // 換過種類、還沒有成功啟動時，不能再換。
  await page.eval(`answers.server_backups.previous = null`);
  for (const [name, button] of [["備份", "還原"], ["備份", "換成 Paper"], ["備份", "換成新的版本"], ["世界", "刪除"], ["世界", "加入 zip"], ["資料包與資源包", "移除"], ["資料包與資源包", "加入 zip"], ["模組", "移除"], ["玩家", "OP"], ["", "等級"]]) {
    if (name) await click(name);
    await click(button);
    await look(`${name}的「${button}」`);
    if (button !== "OP") await click(await page.eval(`!!document.querySelector("dialog")`) ? await page.eval(`[...document.querySelectorAll("dialog button")].some((node) => node.textContent === "取消") ? "取消" : "知道了"`) : name);
  }
  // 建立、匯入，以及關閉視窗前的說明。
  await click("返回");
  await click("匯入現有的伺服器");
  await look("匯入");
  await click("取消");
  await click("建立伺服器");
  await expect.poll(() => page.eval(`[...document.querySelectorAll("button")].some((node) => node.textContent === "選 zip")`)).toBe(true);
  await look("建立");
  await click("選 zip");
  await look("建立，選了世界");
  await click("選別的位置");
  await click("建立");
  await look("沒有建立");
  await click("返回");
  await page.eval(`(async () => {
    Object.assign(card, { condition: "kept", status: { state: "running", since: 1, stuck: false, players: [] } });
    answers.server_list = [card, ...Array.from({ length: 20 }, (_, at) => ({ ...card, id: "n" + at }))];
    const { askBeforeClosing } = await import("/src/tools/servers/closing.ts");
    await askBeforeClosing(() => {}, () => {});
    answers.server_list = [card];
    Object.assign(card, { condition: "stopped", status: null });
  })()`);
  await look("關閉視窗");
  await click("取消");
  await page.eval(`document.querySelector(".kit-entry").click()`);
  await sleep(100);

  // 執行中的：玩家的名稱、主控台。
  await page.eval(`Object.assign(card, { condition: "kept", status: { state: "running", since: 1, stuck: true, players: [${JSON.stringify(STRANGE)}, "Alex"], saving: 5 } })`);
  await expect.poll(() => page.eval(`[...document.querySelectorAll("button")].some((node) => node.textContent === "停止" && node.checkVisibility() && !node.disabled)`), { timeout: 5000 }).toBe(true);
  for (const name of ["總覽", "主控台", "玩家", "線上", "備份"]) {
    await click(name);
    await look(`執行中的${name}`);
  }
  expect(found).toEqual([]);
});

describe("伺服器：真的滑鼠和鍵盤", () => {
  /** 打開伺服器分頁；`setup` 先準備好伺服器。`path` 是依序要按的按鈕。 */
  const open = async (setup: string, path: string[] = [], [width, height]: [number, number] = [1200, 675]) => {
    await page.open(`${url}?theme=builtin&page=text`, width, height);
    await page.eval(`(async () => {
      localStorage.clear();
      await import("/tests-pixel/fake-servers.ts");
      ${setup}
      const { servers } = await import("/src/tools/servers/index.ts");
      app.replaceChildren(kit.tabs([servers]));
    })()`);
    for (const words of path) await tap(await at(words));
  };
  /** 按得到的按鈕、選項或標題中間的位置；有彈窗時只找彈窗裡的。 */
  const at = async (words: string) => {
    const find = `(() => {
      const top = [...document.querySelectorAll("dialog")].at(-1) ?? document;
      const node = [...top.querySelectorAll("button, label, .kit-option")].find((node) => node.textContent.startsWith(${JSON.stringify(words)}) && !node.disabled && node.checkVisibility());
      if (!node) return null;
      node.scrollIntoView({ block: "nearest" });
      const { x, y, width, height } = node.getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2 };
    })()`;
    await expect.poll(() => page.eval(find), { message: `找不到「${words}」` }).not.toBeNull();
    return (await page.eval<{ x: number; y: number }>(find));
  };
  /** 真的按一下。`count` 是連按的第幾下，和瀏覽器自己數的相同。 */
  const tap = async ({ x, y }: { x: number; y: number }, count = 1) => {
    await page.mouse("mouseMoved", x, y);
    for (const type of ["mousePressed", "mouseReleased"]) await page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mousePressed" ? 1 : 0, clickCount: count });
    await page.settle();
  };
  const focus = (label: string) => page.eval(`(() => { const node = document.getElementById([...document.querySelectorAll("label")].find((node) => node.textContent === ${JSON.stringify(label)}).htmlFor); node.focus(); node.select(); })()`);
  const plan = () => page.eval<{ at: string; keep: number }>(`(({ at, keep }) => ({ at, keep }))(fake.here("a").plan)`);

  test("備份：改好一欄按 Tab，存檔的時候接著打下一欄，字都還在，也不會存到一半", async () => {
    await open(`fake.add("a"); fake.delay.server_backup_plan = fake.delay.server_backups = 60;`, ["伺服器 a", "備份"]);
    await sleep(150);
    await focus("時間");
    await page.type("05:00");
    await page.key("Tab");
    await page.eval("document.activeElement.select()");
    for (const letter of "15") { await sleep(120); await page.type(letter); }
    await page.key("Tab");
    await expect.poll(plan).toEqual({ at: "05:00", keep: 15 });
  });

  test("備份：剛打完 1 時伺服器停了，不會存成只留 1 份；上下鍵改的也會存", async () => {
    await open(`fake.add("a", { condition: "kept", status: fake.RUNNING });`, ["伺服器 a", "備份"]);
    await focus("每個世界留幾份自動備份");
    await page.type("1");
    await page.eval(`fake.become("a", null)`);
    await expect.poll(() => page.eval(`fake.calls.filter(({ name }) => name === "server_backups").length`)).toBeGreaterThan(1);
    await sleep(100);
    expect((await plan()).keep).toBe(10);
    await page.type("5");
    await page.key("ArrowUp");
    await page.key("Tab");
    await expect.poll(plan).toEqual({ at: "04:00", keep: 16 });
  });

  const did = () => page.eval<string[]>(`[...fake.calls.map(({ name }) => name).filter((name) => /start|repair/.test(name)), ...fake.asks.map((ask) => ask.do)]`);
  test("一直點「啟動」不會剛啟動就停止，一直點「停止」不會停好又啟動", async () => {
    await open(`fake.add("a"); fake.delay.server_start = 400;`, ["伺服器 a"]);
    const spot = await at("啟動");
    for (let i = 0; i < 8; i++) { await tap(spot, Math.min(i + 1, 3)); await sleep(100); }
    expect(await did()).toEqual(["server_start"]);
    await sleep(600);
    await tap(spot);
    await page.eval(`setTimeout(() => fake.become("a", null), 400); 0`);
    for (let i = 0; i < 8; i++) { await tap(spot); await sleep(100); }
    expect(await did()).toEqual(["server_start", "stop"]);
  });

  test("沒有建立成功，或記憶體填錯時，不用捲動就看得到原因", async () => {
    const seen = (words: string) => page.eval<boolean>(`(() => {
      const node = [...document.querySelectorAll(".t")].find((node) => node.textContent.includes(${JSON.stringify(words)}) && node.checkVisibility());
      if (!node) return false;
      const { x, y, width, height } = node.getBoundingClientRect();
      return node.contains(document.elementFromPoint(x + width / 2, y + height / 2)) && y + height <= innerHeight;
    })()`);
    for (const size of [[960, 540], [1920, 1080]] as [number, number][]) {
      await open(`fake.answers.server_create = () => { throw { kind: "failed", message: "沒有下載到 server.jar：連線中途斷掉。" }; };`, ["建立伺服器", "建立"], size);
      await expect.poll(() => seen("連線中途斷掉"), { message: `${size}：沒有建立的原因` }).toBe(true);
      await focus("記憶體（MB）");
      await page.type("99999");
      expect(await seen("要留 2 GB 給 Windows"), `${size}：記憶體的原因`).toBe(true);
    }
  });

  test("危險的按鈕按兩下，第二下不會變成彈窗裡的確定", async () => {
    // 這個大小時，兩顆「換成空的」剛好疊在一起。
    await open(`fake.add("a").players.broken = [{ file: "ops.json", index: 0, who: "", reason: "沒有名稱" }, { file: "banned-players.json", index: null, who: "", reason: "少了括號" }];`, ["伺服器 a", "玩家"], [960, 540]);
    const spot = await at("把封鎖的玩家換成空的");
    await tap(spot);
    await tap(spot, 2);
    expect(await page.eval(`document.querySelector("dialog .kit-actions button:last-child").getBoundingClientRect().top < ${spot.y}`)).toBe(true);
    expect(await did()).toEqual([]);
    // 停手之後照樣按得到。
    await sleep(600);
    await tap(await at("換成空的"));
    expect(await did()).toEqual(["server_repair"]);
  });
});

test("內建字型沒有的字改用系統字型，不會是方框", async () => {
  await page.open(`${url}?theme=builtin&page=text`);
  await page.eval(`document.querySelector("#app").append(Object.assign(kit.text("鑰匙 ไทย 😀 한"), { id: "odd" }))`);
  await page.settle();
  await page.send("DOM.enable");
  await page.send("CSS.enable");
  const { root } = await page.send("DOM.getDocument");
  const { nodeId } = await page.send("DOM.querySelector", { nodeId: root.nodeId, selector: "#odd" });
  const { fonts } = await page.send("CSS.getPlatformFontsForNode", { nodeId }) as { fonts: { familyName: string; glyphCount: number; isCustomFont: boolean }[] };
  const own = fonts.filter((font) => font.isCustomFont).reduce((sum, font) => sum + font.glyphCount, 0);
  const system = fonts.filter((font) => !font.isCustomFont).reduce((sum, font) => sum + font.glyphCount, 0);
  // 「鑰匙」和三個空白由內建字型畫；泰文 3 個、表情 1 個、韓文 1 個由系統字型畫。
  expect([own, system], JSON.stringify(fonts)).toEqual([5, 5]);
});

// ---------- 對比 ----------

describe.each(styles)("%s：譯文表格的顏色", (kind) => {
  test("遊戲的 16 種顏色都看得清楚，選取的列也一樣", async () => {
    await page.open(`${url}?theme=${kind}&page=table`, 1280, 1000);
    const found = await page.eval<{ name: string; row: number; color: string; rect: Rect }[]>(`(() => {
      const names = "black dark_blue dark_green dark_aqua dark_red dark_purple gold gray dark_gray blue green aqua red light_purple yellow white".split(" ");
      const rows = [0, 1].map((n) => ({ id: "c" + n, where: "顏色", text: "x", translation: "x", shown: { text: names.map((color) => ({ text: color + " ", color })) } }));
      const table = kit.translationTable({ label: "顏色", count: 2, row: (at) => rows[at], onEdit: () => {} });
      document.querySelector("#app").replaceChildren(table);
      table.style.height = "600px";
      return [];
    })()`).then(() => page.settle()).then(() => page.eval<{ name: string; row: number; color: string; rect: Rect }[]>(`[...document.querySelectorAll(".kit-list .kit-tr")].flatMap((tr, row) =>
      [...tr.querySelectorAll(".kit-styled > .t")].map((node) => {
        const { x, y, width, height } = node.getClientRects()[0];
        const d = devicePixelRatio;
        return { name: node.textContent.trim(), row, color: getComputedStyle(node).color, rect: { x: x * d + 1, y: y * d + 1, width: width * d - 2, height: height * d - 2 } };
      }))`));
    expect(found).toHaveLength(32);
    await page.eval(`document.head.insertAdjacentHTML("beforeend", "<style>.t, .t * { color: transparent !important; filter: none !important; }</style>")`);
    await page.settle();
    const image = await page.screenshot();
    const weak = found.flatMap(({ name, row, color, rect }) => {
      let [sum, count] = [0, 0];
      for (const at of pixels(image, rect)) { sum += luminance(image.data.subarray(at)); count++; }
      const value = contrast(luminance(color.match(/[\d.]+/g)!.map(Number)), sum / count);
      return value < 4.5 ? [`${name}（第 ${row + 1} 列）：${value.toFixed(2)}`] : [];
    });
    expect(weak).toEqual([]);
  });

  test("系統字型也看得出粗體與斜體", async () => {
    await page.open(`${url}?theme=${kind}&page=table`, 1280, 1000);
    const ink = async (style: string) => {
      await page.eval(`(() => {
        const row = { id: "a", where: "", text: "x", translation: "x", shown: { text: [{ text: "Harbor 港灣", ${style} }] } };
        const table = kit.translationTable({ label: "樣式", count: 1, row: () => row, onEdit: () => {} });
        document.querySelector("#app").replaceChildren(table);
        table.style.height = "300px";
      })()`);
      await page.settle();
      const rect = await page.eval<Rect>(`(() => {
        const { x, y, width, height } = document.querySelector(".kit-styled > .t").getBoundingClientRect();
        return { x: x * devicePixelRatio, y: y * devicePixelRatio, width: width * devicePixelRatio, height: height * devicePixelRatio };
      })()`);
      const image = await page.screenshot();
      return [...pixels(image, rect)].map((at) => luminance(image.data.subarray(at)));
    };
    const total = (values: number[]) => values.reduce((sum, value) => sum + value, 0);
    const [plain, bold, italic] = [await ink("bold: false"), await ink("bold: true"), await ink("italic: true")];
    expect(total(bold)).toBeGreaterThan(total(plain) * 1.1);
    expect(italic).not.toEqual(plain);
  });
});

describe.each(styles)("%s：清單的一列", (kind) => {
  test("有線隔開；滑鼠或鍵盤移到的那一列才變亮，字仍然看得清楚；「刪除」和別的按鈕隔開", async () => {
    await page.open(`${url}?theme=${kind}&page=text`, 1280, 720);
    await page.eval(`app.replaceChildren(kit.el("div", {}, ...["甲", "乙", "丙"].map((name) => kit.record(name,
      kit.row(name, kit.text("使用中", "done"), kit.text("5.0 GB", "muted"), kit.spacer(), kit.button("切換過去", () => {}), kit.apart(kit.button("刪除", () => {}))),
      kit.text("生存．普通", "muted"), kit.text("讀不到", "error")))))`);
    await page.settle();
    const rows = await page.eval<(Rect & { line: number; gap: number })[]>(`[...document.querySelectorAll(".kit-record")].map((node) => {
      const { x, y, width, height } = node.getBoundingClientRect();
      const [go, remove] = [...node.querySelectorAll("button")].map((button) => button.getBoundingClientRect());
      return { x, y, width, height, line: parseFloat(getComputedStyle(node).borderBottomWidth), gap: remove.left - go.right };
    })`);
    const g = await page.eval<number>("kit.guiPixel()");
    expect(rows.map(({ line, gap }) => line > 0 && gap >= 12 * g)).toEqual([true, true, true]);
    expect(rows[1].y, "兩列之間有空隙的話，滑鼠停在那裡時看不出是哪一列").toBeCloseTo(rows[0].y + rows[0].height, 1);

    const lit = () => page.eval<boolean[]>(`[...document.querySelectorAll(".kit-record")].map((node) => getComputedStyle(node).backgroundColor !== "rgba(0, 0, 0, 0)")`);
    const move = (x: number, y: number) => page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y }).then(() => page.settle());
    await move(1, 719);
    expect(await lit()).toEqual([false, false, false]);
    await move(rows[1].x + rows[1].width / 2, rows[1].y + rows[1].height / 2);
    expect(await lit()).toEqual([false, true, false]);
    const found = await page.eval<{ words: string; color: string; rect: Rect }[]>(`[...document.querySelectorAll(".kit-record")[1].querySelectorAll(".t:not(button .t)")].map((node) => {
      const { x, y, width, height } = node.getBoundingClientRect();
      const d = devicePixelRatio;
      return { words: node.textContent, color: getComputedStyle(node).color, rect: { x: x * d, y: y * d, width: width * d, height: height * d } };
    })`);
    expect(found.map(({ words }) => words)).toEqual(["乙", "使用中", "5.0 GB", "生存．普通", "讀不到"]);
    await page.eval(`document.head.insertAdjacentHTML("beforeend", "<style>.t { visibility: hidden !important; }</style>")`);
    await page.settle();
    const image = await page.screenshot();
    const values = found.map(({ words, color, rect }) => {
      const back = [...pixels(image, rect)].map((at) => luminance(image.data.subarray(at)));
      return { words, value: contrast(luminance(color.match(/[\d.]+/g)!.map(Number)), back.reduce((sum, value) => sum + value, 0) / back.length) };
    });
    console.log(`${kind} 變亮的一列：${values.map(({ words, value }) => `${words} ${value.toFixed(2)}`).join("、")}`);
    expect(values.filter(({ value }) => value < 4.5)).toEqual([]);

    await move(1, 719);
    await page.eval("document.activeElement.blur()");
    await page.key("Tab");
    expect(await lit(), "鍵盤走到第一列的按鈕").toEqual([true, false, false]);
  });
});

describe.each(styles)("%s：文字與背景的對比", (kind) => {
  test.each(["sheet", "items", "nogame", "dialog", "table"])("%s", async (name) => {
    await page.open(`${url}?theme=${kind}&page=${name}`, 1280, 1000);
    const found = await page.eval<{ words: string; color: string; rect: Rect }[]>(`(() => {
      const d = devicePixelRatio;
      const top = document.querySelector("dialog[open]") ?? document;
      return [...top.querySelectorAll(".t")].flatMap((node) => {
        // 停用的按鈕和說明框（顏色由使用者決定，計畫 3.5）不算。
        if (!node.textContent.trim() || !node.checkVisibility() || node.closest(":disabled, .kit-tooltip, .kit-drop-hint")) return [];
        const range = document.createRange();
        range.selectNodeContents(node);
        const { x, y, width, height } = range.getBoundingClientRect();
        const clip = node.closest(".kit-scroll, .kit-mirror, .sheet")?.getBoundingClientRect();
        if (clip && (y < clip.top || y + height > clip.bottom)) return [];
        const right = Math.min(x + width, clip?.right ?? Infinity);
        return [{ words: node.textContent.slice(0, 16), color: getComputedStyle(node).color, rect: { x: x * d, y: y * d, width: (right - x) * d, height: height * d } }];
      });
    })()`);
    expect(found.length).toBeGreaterThan(3);
    await page.eval(`document.head.insertAdjacentHTML("beforeend", "<style>.t { visibility: hidden !important; }</style>")`);
    await page.settle();
    const image = await page.screenshot();
    let lowest = { value: Infinity, words: "" };
    for (const { words, color, rect } of found) {
      const ink = luminance(color.match(/[\d.]+/g)!.map(Number));
      // 背景有花紋，取字後面全部像素的平均亮度。
      let [sum, count] = [0, 0];
      for (const at of pixels(image, rect)) { sum += luminance(image.data.subarray(at)); count++; }
      if (count === 0) continue;
      const value = contrast(ink, sum / count);
      if (value < lowest.value) lowest = { value, words };
    }
    console.log(`${kind} ${name}：${found.length} 段文字，最低對比 ${lowest.value.toFixed(2)}（${lowest.words}）`);
    expect(lowest.value, lowest.words).toBeGreaterThanOrEqual(4.5);
  });
});
