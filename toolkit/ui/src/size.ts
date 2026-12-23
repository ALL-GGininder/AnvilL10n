// 介面大小：視窗最下面的「介面大小」和地圖翻譯的「設定」共用。
import { changeSettings } from "./api";
import * as kit from "./kit";

type Size = "auto" | "2" | "4";

/** 選了就套用並存檔；不能存檔時呼叫 `onError`。 */
export function sizeDropdown(onError: (error: unknown) => void): HTMLElement {
  const options: { value: Size; label: string }[] = [
    { value: "auto", label: "自動" }, { value: "2", label: "2 倍（小）" }, { value: "4", label: "4 倍（大）" },
  ];
  return kit.dropdown<Size>(options, String(kit.scaleChoice() ?? "auto") as Size, (value) => {
    const scale = value === "auto" ? null : (Number(value) as kit.Scale);
    kit.setScale(scale);
    changeSettings({ scale }).catch(onError);
  }, "介面大小：");
}

export function sizeDialog(): void {
  const said = kit.el("div");
  const box: HTMLDialogElement = kit.dialog({
    title: "介面大小",
    body: [
      sizeDropdown((error) => said.replaceChildren(kit.message("error", String(error)))),
      kit.text("自動：視窗夠大時用 4 倍，不夠大時用 2 倍。", "soft", { wrap: true }), said,
    ],
    actions: [kit.button("關閉", () => box.close())],
  });
}
