// 「附魔優先順序」：一鍵最高附魔遇到不能並存的附魔時，先選哪一個。
import { type EnchantGroup, changeSettings, enchantGroups } from "../api";
import * as kit from "../kit";

const ids = (groups: EnchantGroup[]) => groups.flatMap((group) => group.enchantments.map((e) => e.id));

export async function enchantOrderDialog(): Promise<void> {
  const { groups, default: usual } = await enchantGroups();
  const said = kit.el("div");
  const list = kit.scrollArea("附魔優先順序");

  const draw = (focus?: { id: string; by: number }) => {
    const { scrollTop } = list;
    list.replaceChildren(...groups.map(({ label, enchantments }) => kit.stack(
      kit.text(label, "warning"),
      ...enchantments.map(({ id, name }, at) => {
        const step = (title: string, by: number) => {
          const node = kit.button(title, () => {
            [enchantments[at], enchantments[at + by]] = [enchantments[at + by], enchantments[at]];
            draw({ id, by });
          }, { disabled: enchantments[at + by] === undefined });
          node.ariaLabel = `${name}${title}`;
          Object.assign(node.dataset, { id, by });
          return node;
        };
        return kit.row(kit.text(`${at + 1}. ${name}`), kit.spacer(), step("上移", -1), step("下移", 1));
      }))));
    list.scrollTop = scrollTop;
    if (!focus) return;
    // 移到最前或最後時，那顆按鈕不能再按，焦點換到另一顆。
    const of = (by: number) => list.querySelector<HTMLButtonElement>(`[data-id="${CSS.escape(focus.id)}"][data-by="${by}"]:not(:disabled)`);
    (of(focus.by) ?? of(-focus.by))?.focus();
  };
  draw();

  const save = kit.button("儲存", async () => {
    const order = ids(groups);
    save.disabled = true;
    try {
      await changeSettings({ enchant_order: order.join() === usual.join() ? null : order });
      box.close();
      kit.toast("已儲存附魔優先順序");
    } catch (error) {
      save.disabled = false;
      said.replaceChildren(kit.message("error", String(error)));
    }
  }, { tone: "primary" });
  const reset = kit.button("恢復預設", () => {
    for (const { enchantments } of groups) enchantments.sort((a, b) => usual.indexOf(a.id) - usual.indexOf(b.id));
    draw();
  });
  const box: HTMLDialogElement = kit.dialog({
    title: "附魔優先順序",
    body: [kit.text("「一鍵最高附魔」遇到不能並存的附魔時，選排在前面的。", "soft", { wrap: true }), list, said],
    actions: [reset, kit.button("取消", () => box.close()), save],
  });
}
