import { beforeEach, expect, test, vi } from "vitest";
import { numberField, tabs } from "../src/kit";

beforeEach(() => document.body.replaceChildren());

test("頁籤第一次切到時才建立內容，左右鍵可以切換", () => {
  const mountA = vi.fn();
  const mountB = vi.fn();
  document.body.append(tabs([
    { id: "a", title: "甲", mount: mountA },
    { id: "b", title: "乙", mount: mountB },
  ]));
  const [a, b] = document.querySelectorAll<HTMLButtonElement>("[role=tab]");
  const [panelA, panelB] = document.querySelectorAll<HTMLElement>("[role=tabpanel]");
  expect(mountA).toHaveBeenCalledOnce();
  expect(mountB).not.toHaveBeenCalled();

  a.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
  expect(mountB).toHaveBeenCalledOnce();
  expect(document.activeElement).toBe(b);
  expect([panelA.hidden, panelB.hidden]).toEqual([true, false]);

  b.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
  expect([panelA.hidden, panelB.hidden]).toEqual([false, true]);
  expect(mountA).toHaveBeenCalledOnce();
});

test("清空數字欄代表照原版", () => {
  const seen: (number | undefined)[] = [];
  const input = numberField(5, (value) => seen.push(value), { min: 0, max: 255 });
  expect([input.value, input.min, input.max]).toEqual(["5", "0", "255"]);
  for (const value of ["7", ""]) {
    input.value = value;
    input.dispatchEvent(new Event("input"));
  }
  expect(seen).toEqual([7, undefined]);
});
