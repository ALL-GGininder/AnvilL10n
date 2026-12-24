import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "vitest";
import { bundled, licenseTexts, render } from "../../scripts/licenses.mjs";
import { dependencies } from "../../package.json";

const one = (name: string, texts: string[], license: string | null = "MIT") => ({ name, version: "1.2.3", license, source: `https://crates.io/crates/${name}/1.2.3`, texts });

test("列出每個套件、來源，相同的授權文字只寫一次", () => {
  const text = render([one("alpha", ["甲授權"]), one("beta", ["甲授權", "乙授權"], "MPL-2.0")]);
  expect(text).toContain("beta 1.2.3\n  授權：MPL-2.0\n  原始碼：https://crates.io/crates/beta/1.2.3\n  全文：[1] [2]");
  expect(text.split("甲授權")).toHaveLength(2);
});

test("少了授權文字就不能打包", () => {
  expect(() => render([one("alpha", ["甲授權"]), one("beta", [])])).toThrow("beta 1.2.3");
  expect(() => render([one("gamma", ["甲授權"], null)])).toThrow("gamma 1.2.3");
});

test("打包進介面的 npm 套件全部列出，都有授權文字", () => {
  const packages = bundled();
  expect(packages.map(({ name }) => name)).toEqual(Object.keys(dependencies).sort());
  expect(packages.length).toBeGreaterThan(1);
  expect(render(packages)).toContain("@xterm/xterm 6.0.0\n  授權：MIT");
});

test("認得各種授權檔的名稱", () => {
  const folder = mkdtempSync(join(tmpdir(), "licenses-"));
  try {
    for (const name of ["LICENSE-MIT", "COPYING.txt", "NOTICE", "README.md"]) writeFileSync(join(folder, name), `${name}\r\n內容`);
    expect(licenseTexts(folder)).toEqual(["COPYING.txt\n內容", "LICENSE-MIT\n內容", "NOTICE\n內容"]);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});
