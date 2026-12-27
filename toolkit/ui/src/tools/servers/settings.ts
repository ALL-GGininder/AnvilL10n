// 設定頁：記憶體、Java、圖示，以及 server.properties 的每一欄。只送出改過的，密碼不顯示。
import {
  type ServerField, type ServerMachine, type ServerSettings, type SettingsRefusal, configureServer, pickPath, saveServerSettings, serverIcon, serverPicture, serverSettings, setServerIcon,
} from "../../api";
import * as kit from "../../kit";
import { keep } from "../shared/unsaved";
import { confirm, failed } from "./desk";
import type { Context, Section } from "./server";
import { reasonOf } from "./words";

const ICON = 64;

/** 改成這個值之前要先說清楚。 */
const DANGERS: Record<string, { value: string; title: string; lines: string[]; action: string }> = {
  "online-mode": { value: "false", title: "關閉正版驗證？", lines: ["任何人都能冒用別人的名稱進來，包括 OP 的名稱。", "只適合在自己家裡的網路使用。"], action: "關閉驗證" },
  "white-list": { value: "false", title: "關閉白名單？", lines: ["知道位址的人都進得來。"], action: "關閉白名單" },
  "enable-rcon": { value: "true", title: "開放 RCON？", lines: ["知道密碼的人可以從別的電腦執行任何指令，包括刪掉世界。", "AnvilKit 用不到它。"], action: "開放" },
  "management-server-enabled": { value: "true", title: "開放管理協定？", lines: ["知道密碼的程式可以管理這個伺服器。", "AnvilKit 用不到它。"], action: "開放" },
  hardcore: { value: "true", title: "打開極限模式？", lines: ["玩家死亡之後只能旁觀，不能重生。"], action: "打開" },
};

const machineOf = ({ memory_mb, java, awake, restart }: ServerMachine): ServerMachine => ({ memory_mb, java, awake, restart });

export function settingsSection(context: Context): Section {
  const { id } = context;
  const node = kit.fill();
  const changes = new Map<string, string>();
  let machine: ServerMachine | null = null;
  let view: ServerSettings;
  let words = "";

  const problem = kit.message("error", "");
  const say = (kind: kit.MessageKind | null, text = "") => {
    problem.hidden = kind === null;
    if (kind) {
      problem.className = `kit-message kit-${kind}`;
      problem.replaceChildren(...kit.message(kind, text).childNodes);
    }
  };
  const dirty = () => changes.size > 0 || machine !== null;
  const count = kit.text("", "warning");
  const saveButton = kit.button("存檔", () => save(view.stamp), { tone: "primary" });
  const undoButton = kit.button("復原", () => { changes.clear(); machine = null; void load(); });
  let saving = false;
  /** 選過幾次「放棄修改」。 */
  let dropped = 0;
  const update = () => {
    saveButton.disabled = undoButton.disabled = saving || !dirty();
    kit.setText(count, dirty() ? `改了 ${changes.size + (machine ? 1 : 0)} 項，還沒存檔` : "");
  };
  const set = (key: string, value: string) => {
    if (value === (view.values[key] ?? "")) changes.delete(key);
    else changes.set(key, value);
    update();
  };
  const invalid = new Map<string, (reason: string | null) => void>();

  const save = async (stamp: string | null) => {
    const most = Math.max(1024, view.total_mb - 2048);
    if (machine && !(Number.isInteger(machine.memory_mb) && machine.memory_mb >= 1024 && machine.memory_mb <= most)) return say("error", `沒有存檔。記憶體要是 1024 到 ${most} 的整數（MB），要留 2 GB 給 Windows。`);
    say(null);
    invalid.forEach((mark) => mark(null));
    // 存檔的時候還可以繼續改，所以只拿掉送出去的那些。
    const [sent, wanted, before, mine] = [new Map(changes), machine, view, dropped];
    saving = true;
    update();
    try {
      if (wanted) {
        await configureServer(id, wanted);
        // 送出之後又改回原來的，也是一項修改。
        if (machine === wanted) machine = null;
        else if (mine === dropped) machine ??= machineOf(before);
        view = { ...view, ...wanted };
      }
      if (sent.size) await saveServerSettings(id, Object.fromEntries(sent), stamp);
      sent.forEach((value, key) => {
        if (changes.get(key) === value) changes.delete(key);
        else if (mine === dropped && !changes.has(key) && !before.secrets.includes(key)) changes.set(key, before.values[key] ?? "");
      });
      // 重讀好之前也可能又改回原來的，要和存好的比。
      view = { ...view, values: { ...view.values, ...Object.fromEntries(sent) } };
      saving = false;
      await load();
      kit.toast("已經存檔", context.card().condition === "kept" ? "重新啟動伺服器後生效" : "");
    } catch (error) {
      saving = false;
      // 已經選了放棄修改。
      if (context.left() || mine !== dropped) return;
      const refusal = error as SettingsRefusal;
      if (refusal.kind === "changed") {
        const box = kit.dialog({
          title: "設定檔在外面被改過", body: [kit.text("可能是伺服器自己改的，或有人用別的程式改了。要用外面的內容重新開始，還是把你改的寫進去？其他欄位會保留外面的內容。", "normal", { wrap: true })],
          actions: [kit.button("重新讀取", () => { box.close(); changes.clear(); void load(); }), kit.button("寫入我改的", () => { box.close(); return save(null); })],
        });
      } else if (refusal.kind === "fields") {
        const names = Object.entries(refusal.fields).map(([key, reason]) => `${nameOf(key)}：${reason}`);
        say("error", `沒有存檔。${names.join("；")}。`);
        Object.entries(refusal.fields).forEach(([key, reason]) => invalid.get(key)?.(reason));
      } else say("error", reasonOf(error));
      update();
    }
  };
  const nameOf = (key: string) => view.groups.flatMap((group) => group.fields).find((field) => field.key === key)?.name ?? key;

  /** 一欄的控制項。 */
  const control = (field: ServerField): HTMLElement => {
    const { key, name, kind } = field;
    const value = changes.get(key) ?? view.values[key] ?? "";
    /** 危險的值先問；不要的話換回原來的。 */
    const change = (next: string, back: () => void) => {
      const danger = DANGERS[key];
      if (danger?.value !== next || view.values[key] === next) return set(key, next);
      back();
      confirm(danger.title, danger.lines, danger.action, () => { set(key, next); draw(); });
    };
    if (kind === "bool") {
      const box = kit.checkbox(name, value === "true", (checked) => change(String(checked), () => box.setChecked(!checked)));
      return box;
    }
    if (kind === "choice") {
      const choices = field.choices ?? [];
      const known = choices.some((choice) => choice.value === value);
      return kit.field(name, kit.dropdown([...(known ? [] : [{ value, label: value }]), ...choices], value, (next) => set(key, next)));
    }
    // 說明可以有兩行；其他的欄位有換行時，單行的輸入框會把它弄丟。
    if (kind === "text" && (key === "motd" || /[\r\n]/.test(value))) {
      // 網路上教人打 \n 和 \u00A7，那是檔案裡的寫法，換成真的換行和 §。
      const real = (text: string) => (key === "motd" ? text.replace(/\\n/g, "\n").replace(/\\u([0-9a-f]{4})/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16))) : text);
      const area = kit.textArea(value, (next) => set(key, real(next)), { font: "system", rows: 2 });
      invalid.set(key, area.setInvalid);
      return kit.field(name, area);
    }
    const secret = kind === "secret";
    const input = kit.textField(secret ? changes.get(key) ?? "" : value, (next) => {
      if (secret && next === "") { changes.delete(key); update(); } else if (secret) { changes.set(key, next); update(); } else set(key, next);
      input.setInvalid(kind === "number" && !/^\s*-?\d+\s*$/.test(next) ? "請填整數" : null);
    }, { font: "system", placeholder: secret ? (view.secrets.includes(key) ? "已經設定，不顯示。輸入新的才會改" : "還沒有設定") : "" });
    if (secret) input.input.type = "password";
    invalid.set(key, input.setInvalid);
    return kit.field(name, input);
  };

  const row = (field: ServerField): HTMLElement[] => {
    const now = view.running[field.key];
    const waiting = context.card().condition === "kept" && now !== undefined && now !== (view.values[field.key] ?? "");
    return [
      control(field),
      ...(field.note ? [kit.text(field.note, "muted", { wrap: true })] : []),
      ...(waiting ? [kit.text(`目前用的是「${now}」，重新啟動後才會換成新的。`, "warning", { wrap: true })] : []),
    ];
  };

  const picture = kit.el("img", { width: ICON, height: ICON, alt: "目前的圖示", hidden: true });
  let turn = 0;
  /** 每個世界的圖示不同，所以每次讀設定都重讀。 */
  const showIcon = async () => {
    const mine = ++turn;
    const bytes = await serverIcon(id).catch(() => new ArrayBuffer(0));
    const url = bytes.byteLength ? await dataUrl(new Blob([bytes], { type: "image/png" })) : null;
    if (mine !== turn) return;
    picture.hidden = url === null;
    if (url) picture.src = url;
  };
  const icon = (): HTMLElement => {
    const pick = async () => {
      try {
        const path = await pickPath({ kind: "open", title: "選擇伺服器的圖示", extensions: ["png", "jpg", "jpeg"] });
        if (path === null) return;
        await setServerIcon(id, await shrink(await serverPicture(path)));
        await showIcon();
        kit.toast("換好圖示了", "重新啟動後，朋友的伺服器清單就會看到");
      } catch (error) { failed("沒有換圖示", error); }
    };
    return kit.row(picture, kit.button("換圖示", pick), kit.text("會縮成 64×64", "muted"));
  };

  const body = kit.scrollArea("伺服器設定");
  const draw = () => {
    // 存檔途中可能還在打字，重畫之後要停在同一欄。
    const inputs = () => [...body.querySelectorAll<HTMLInputElement>("input, textarea, button")];
    const typed = (node?: HTMLInputElement | null) => node?.type === "text" || node?.type === "textarea";
    const typing = document.activeElement as HTMLInputElement | null;
    const at = typing ? inputs().indexOf(typing) : -1;
    const caret = at >= 0 && typed(typing) ? typing!.selectionStart : null;
    invalid.clear();
    const wanted = (field: ServerField) => `${field.name}${field.key}${field.note ?? ""}`.toLowerCase().includes(words);
    const { memory_mb: memory, java, awake, restart } = machine ?? machineOf(view);
    const own = (next: Partial<ServerMachine>) => {
      const saved = machineOf(view);
      const now: ServerMachine = { ...saved, ...machine, ...next };
      machine = (Object.keys(saved) as (keyof ServerMachine)[]).every((key) => now[key] === saved[key]) ? null : now;
      update();
    };
    const pickJava = async () => {
      const path = await pickPath({ kind: "open", title: "選擇 java.exe", extensions: ["exe"] }).catch(() => null);
      if (path !== null) { own({ java: path }); draw(); }
    };
    body.replaceChildren(
      ...(words ? [] : [
        kit.heading("這台電腦"), pictures,
        kit.field("記憶體（MB）", kit.numberField(memory, (next) => { if (next !== undefined) own({ memory_mb: next }); }, { min: 1024, max: Math.max(1024, view.total_mb - 2048), step: 512, buttons: true })),
        kit.row(kit.text(`Java：${java ?? "自動選擇"}`, "normal", { wrap: true }), kit.button("選別的 Java", pickJava), ...(java ? [kit.button("改回自動", () => { own({ java: null }); draw(); })] : [])),
        kit.heading("執行"),
        kit.field("不讓電腦睡眠", kit.dropdown([{ value: "off", label: "關閉" }, { value: "players", label: "有玩家在線時" }, { value: "running", label: "伺服器執行時" }], awake, (next) => own({ awake: next }))),
        kit.text("螢幕照樣會關。闔上筆電、按電源鍵或自己選睡眠時擋不住；用電池時，新型的筆電仍然會睡。", "muted", { wrap: true }),
        kit.checkbox("當掉後自動重開", restart, (next) => own({ restart: next })),
        kit.text("等 10 秒、1 分鐘、5 分鐘各試一次。連接埠被占用、世界壞掉等再試也不會好的問題，馬上停下來。", "muted", { wrap: true }),
      ]),
      ...view.groups.flatMap((group) => {
        const fields = group.fields.filter(wanted);
        return fields.length ? [kit.heading(group.title), ...fields.flatMap(row)] : [];
      }),
      ...(view.others.filter((key) => key.toLowerCase().includes(words)).length ? [
        kit.heading("其他欄位"), kit.text("AnvilKit 不認得這些，可能是模組或別的程式加的。", "muted", { wrap: true }),
        ...view.others.filter((key) => key.toLowerCase().includes(words)).flatMap((key) =>
          row({ key, name: key, kind: view.secrets.includes(key) ? "secret" : "text" })),
      ] : []));
    const again = inputs()[at];
    again?.focus();
    if (caret !== null && typed(again)) again.setSelectionRange(caret, caret);
    update();
  };

  const pictures = icon();
  let reading = 0;
  const load = async () => {
    const mine = ++reading;
    void showIcon();
    try {
      const next = await serverSettings(id);
      if (mine !== reading) return;
      view = next;
      say(null);
      draw();
    } catch (error) { if (mine === reading) say("error", reasonOf(error)); }
  };
  const forget = keep({ unsaved: dirty, save: async () => {}, what: "伺服器設定" });

  node.append(kit.row(kit.textField("", (next) => { words = next.toLowerCase(); if (view) draw(); }, { label: "搜尋設定", placeholder: "搜尋設定" }), count, undoButton, saveButton), problem, body);
  say(null);
  update();
  void load();
  context.onChange(() => { if (view && !dirty()) void load(); });
  return {
    node,
    shown: () => { if (dirty()) void showIcon(); else void load(); },
    leaving(go) {
      if (!dirty()) return false;
      confirm("設定還沒存檔", ["離開的話，剛才改的會不見。"], "放棄修改", () => {
        dropped++;
        changes.clear();
        machine = null;
        void load();
        go();
      });
      return true;
    },
    dirty,
    closed: forget,
  };
}

const dataUrl = (blob: Blob) => new Promise<string>((done, fail) => {
  const reader = new FileReader();
  reader.onload = () => done(reader.result as string);
  reader.onerror = () => fail(reader.error);
  reader.readAsDataURL(blob);
});

/** 縮成 64×64 的 PNG。長方形的置中，空的地方透明。 */
async function shrink(bytes: ArrayBuffer): Promise<number[]> {
  const bitmap = await createImageBitmap(new Blob([bytes])).catch(() => { throw "這張圖打不開，可能壞了。"; });
  const canvas = kit.el("canvas", { width: ICON, height: ICON });
  const ratio = ICON / Math.max(bitmap.width, bitmap.height);
  const [width, height] = [Math.max(1, bitmap.width * ratio), Math.max(1, bitmap.height * ratio)];
  const paint = canvas.getContext("2d")!;
  paint.imageSmoothingQuality = "high";
  paint.drawImage(bitmap, (ICON - width) / 2, (ICON - height) / 2, width, height);
  bitmap.close();
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/png"));
  if (!blob) throw "這張圖不能轉成 PNG。";
  return [...new Uint8Array(await blob.arrayBuffer())];
}
