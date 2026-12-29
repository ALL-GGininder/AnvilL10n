// 產生 README 的封面 docs/images/cover.png（2560×1280）。
// 重做：改 cover.html，再執行 node design/cover/render.cjs（需要 Playwright 和它的 Chromium）。
const path = require("node:path");
const { pathToFileURL } = require("node:url");
const { chromium } = require("playwright");

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 2 });
  await page.goto(pathToFileURL(path.join(__dirname, "cover.html")).href);
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: path.join(__dirname, "../../docs/images/cover.png") });
  await browser.close();
})();
