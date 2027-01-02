// 在 AnvilKit 裡叫使用者自己的 Claude Code 翻譯（P4-U3）：一排按鈕與狀態，需要時先說明、登入或確認收費。
//
// 能不能開始由 Rust 決定（src-tauri/src/commands/agent.rs），這裡只照它說的原因帶使用者做下一步。
import {
  type AgentCheck, type AgentRefusal, type AgentState, type AgentTask, type Kind, agentCheck, agentState, changeSettings, startAgent, stopAgent,
} from "../../../api";
import * as kit from "../../../kit";
import { agentDialog } from "../agent";
import { isAway } from "../away";
import { HERE } from "../privacy";
import { terminalDialog } from "./terminal";

/** 每隔多久看一次。 */
const POLL_MS = 1000;
/** 沒有人在翻時多久看一次，和藏起來的分頁多久看一次自己顯示了沒有。 */
const IDLE_MS = 2000;
const HIDDEN_MS = 500;
const MODELS: { value: string; label: string }[] = [
  { value: "", label: "帳號預設" }, { value: "sonnet", label: "Sonnet" }, { value: "haiku", label: "Haiku（最省額度）" }, { value: "opus", label: "Opus（最耗額度）" },
];
const MODEL_KEY = "claude-model";
const WORDS_OF: Record<Kind, string> = { map: "地圖", mods: "模組" };
const WORDS: Record<Kind, Record<AgentTask, string>> = { map: { names: "名稱", text: "其他文字" }, mods: { names: "常用詞", text: "其他文字" } };

export type Stage = "names" | "waiting_for_person" | "text" | "done";

export interface ClaudeControl extends HTMLDivElement {
  /** 專案的階段變了。 */
  setStage(stage: Stage): void;
  /** 正在翻譯，或終端機開著。 */
  readonly busy: boolean;
  /** 要離開這個專案了：停止並清掉。 */
  leave(): void;
}

export interface ClaudeOptions {
  kind: Kind;
  /** 專案資料夾的名稱；不是這一個的結果不在這裡說。 */
  workspace: string;
  /** 交回了譯文或停下來了，畫面可以馬上更新。 */
  onChange(): void;
  /** 說明一件事；使用者正在打字時要等他改完才顯示。 */
  say(title: string, ...body: kit.Child[]): void;
  /** 這一排有沒有「連接其他 Agent」；沒有的時候，別的地方要放一個。 */
  onConnect?(shown: boolean): void;
}

/** 看過的結果；換了畫面再回來時，不必再說一次。 */
const told: Record<Kind, number> = { map: 0, mods: 0 };

const isRefusal = (error: unknown): error is AgentRefusal => typeof error === "object" && error !== null && "kind" in error;
const said = (error: unknown): string => (isRefusal(error) && error.kind === "other" ? error.message : String(error));

export function claudeRow(options: ClaudeOptions): ClaudeControl {
  const node = kit.el("div", { className: "claude-row" }) as HTMLDivElement;
  const { kind, say } = options;
  const words = WORDS[kind];
  let stage: Stage | undefined;
  let check: AgentCheck | null = null;
  let now: AgentState | null = null;
  let starting = false;
  let stopping = false;
  let gone = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const stored = localStorage.getItem(MODEL_KEY) ?? "";
  let model = MODELS.some(({ value }) => value === stored) ? stored : "";

  // ---------- 下一步 ----------

  /** 看過說明、而且記下來了才往下走。 */
  const explain = (then: () => void) => {
    const said = kit.el("div");
    const go = kit.button("知道了，繼續", async () => {
      go.disabled = true;
      try {
        await changeSettings({ agent_read: true });
      } catch (error) {
        go.disabled = false;
        return void said.replaceChildren(kit.message("error", `沒有記下來，所以還不能開始：${String(error)}`));
      }
      box.close();
      then();
    }, { tone: "primary" });
    const box: HTMLDialogElement = kit.dialog({
      title: "在這裡翻譯之前",
      body: [kit.message("info", `${WORDS_OF[kind]}的文字會離開這台電腦。`), ...HERE.map((line) => kit.text(line, "soft", { wrap: true })), said],
      actions: [kit.button("取消", () => box.close()), go],
    });
  };
  const metered = (then: () => void) => {
    const box: HTMLDialogElement = kit.dialog({
      title: "這會另外收費",
      body: [kit.message("warning", "你的 Claude Code 用的是 API key 或其他雲端服務，會依用量另外收費，不算在訂閱裡。"),
        kit.text("文字很多時可能要翻好幾百批。可以隨時停止，已經交回的譯文都會留著。", "soft", { wrap: true })],
      actions: [kit.button("取消", () => box.close()), kit.button("我知道，繼續", () => { box.close(); then(); }, { tone: "primary" })],
    });
  };
  const install = () => {
    const page = check?.install_page ?? "";
    const link = kit.textField(page, () => {}, { label: "安裝說明的網址", readOnly: true });
    const box: HTMLDialogElement = kit.dialog({
      title: "先安裝 Claude Code",
      body: [
        kit.text("在這裡翻譯，用的是你自己安裝、自己登入的 Claude Code。安裝說明在下面的網址；裝好後按「再檢查一次」。", "soft", { wrap: true }), link,
        kit.text("已經有別的 AI 助理時，也可以按「連接其他 Agent」。", "muted", { wrap: true }),
      ],
      actions: [
        kit.button("複製網址", () => void navigator.clipboard.writeText(page).then(() => kit.toast("已複製"), () => link.input.select())),
        kit.button("再檢查一次", () => { box.close(); void look(); }, { tone: "primary" }),
      ],
    });
  };
  const login = async () => {
    try {
      await terminalDialog({
        title: "登入 Claude", kind, login: true, model: null, allowApiKey: false,
        hint: "登入由 Claude Code 處理，AnvilKit 看不到你的帳號和密碼。瀏覽器沒有自動開啟時，選取下面的網址，按 Ctrl+C 複製。",
        onEnd: () => { void look(); void poll(); },
      });
    } catch (error) {
      refused(error, () => void login(), "不能登入");
    }
  };
  /** 沒有開始：照原因帶使用者做下一步，做完再試一次。 */
  const refused = (error: unknown, again: (allowApiKey: boolean) => void, title: string) => {
    if (gone) return;
    if (isRefusal(error)) {
      switch (error.kind) {
        case "unread": return explain(() => again(false));
        case "metered": return metered(() => again(true));
        case "no_claude": check = check && { ...check, claude: false }; draw(); return install();
        case "logged_out": check = check && { ...check, billing: null }; draw(); return void login();
      }
    }
    say(title, kit.message("error", said(error)));
  };

  // ---------- 開始與停止 ----------

  /** 開得起來，就代表已經在別的地方裝好、登入了；不更新的話，這一排會一直叫人安裝。 */
  const works = () => {
    if (!check?.claude || check.billing === null) void look();
  };
  const start = async (task: AgentTask, allowApiKey = false): Promise<void> => {
    if (starting) return;
    starting = true;
    draw();
    try {
      await startAgent(kind, task, model || null, allowApiKey);
      starting = false;
      works();
      // 準備的時候已經換了地圖：`leave` 那時還沒有東西可以停。
      if (gone) return void stopAgent().catch(() => {});
      await poll();
    } catch (error) {
      starting = false;
      draw();
      refused(error, (allow) => void start(task, allow), "沒有開始翻譯");
      // 可能是另一個分頁正在翻，要看得出來。
      void poll();
    }
  };
  const talk = async (allowApiKey = false): Promise<void> => {
    if (starting) return;
    starting = true;
    draw();
    try {
      await terminalDialog({
        title: "和 Claude 對話", kind, login: false, model: model || null, allowApiKey, prompt: check?.prompt ?? "",
        hint: "Claude 只能用翻譯的工具，不能改你的檔案。第一次會問要不要信任資料夾：按 ↓ 選「Yes」，再按 Enter。之後按「送出翻譯指示」就開始翻。",
        onEnd: () => { void poll(); options.onChange(); },
      });
      await poll();
    } catch (error) {
      refused(error, (allow) => void talk(allow), "終端機開不起來");
    } finally {
      starting = false;
      draw();
    }
  };
  const stop = async () => {
    stopping = true;
    draw();
    await stopAgent().catch((error) => say("沒有停下來", kit.message("error", String(error))));
    stopping = false;
    await poll();
  };

  // ---------- 狀態 ----------

  const look = async () => {
    check = await agentCheck(kind).catch(() => null);
    if (!gone) draw();
  };
  const report = ({ last }: AgentState) => {
    // 兩個分頁共用同一個執行，各說各的。
    if (!last || last.kind !== kind || last.serial <= told[kind]) return;
    told[kind] = last.serial;
    if (last.workspace !== options.workspace) return;
    const kept = last.accepted > 0 ? `這次交回 ${last.accepted} 筆，都存好了。` : "";
    const { outcome } = last;
    switch (outcome.kind) {
      case "done":
        kit.toast(last.task === "names" ? `${words.names}都翻好了` : "Claude 翻完了", last.task === "names" ? "看過之後按「全部確認」，就可以翻其他文字。" : kept, 10);
        break;
      case "stopped": kit.toast("已停止翻譯", kept); break;
      case "back": say(`要先處理${words.names}`, kit.message("warning", `有${words.names}要先翻好、確認，才能繼續翻其他文字。${kept}`)); break;
      case "no_progress":
        say("沒有翻成", kit.message("warning", "Claude 這一輪沒有交回合格的譯文，已經停止，才不會一直用掉額度。"),
          kit.text(`可以換一個模型再試，或在「待你確認」看原因、自己翻。${kept}`, "soft", { wrap: true }));
        break;
      case "failed":
        say("翻譯停止了", kit.message("error", outcome.message), ...(kept ? [kit.text(kept, "soft", { wrap: true })] : []));
        // 登入過期時，按鈕要換成「登入 Claude」。
        if (outcome.reason === "login") check = check && { ...check, billing: null };
        void (outcome.reason === "login" ? null : look());
    }
  };
  /** 只更新這一排；問不到時留著原來的，下次再問，不能重建整個畫面。 */
  const poll = async (): Promise<void> => {
    clearTimeout(timer);
    if (gone) return;
    // 沒有在翻，又看不到這一頁時不必問；回來馬上就會再問。這一排自己也會藏起來，所以從外面一層看。
    if (!taken() && isAway(node.parentElement)) {
      timer = setTimeout(() => void poll(), HIDDEN_MS);
      return;
    }
    const next = await agentState().catch(() => null);
    if (gone) return;
    if (next) {
      const before = now?.active;
      now = next;
      report(next);
      if (next.active?.kind === kind && next.active.accepted !== before?.accepted) options.onChange();
      draw();
    }
    clearTimeout(timer);
    // 另一個分頁也可能開始翻，所以沒有人在翻時也要看。
    timer = setTimeout(() => void poll(), taken() ? POLL_MS : IDLE_MS);
  };
  /** 正在翻這個分頁的。 */
  const busy = () => starting || now?.active?.kind === kind || now?.terminal?.kind === kind;
  /** 任何一個分頁在用；同時只能有一個。 */
  const taken = () => Boolean(now?.active) || (now?.terminal ?? null) !== null;

  // ---------- 畫面 ----------

  // 翻譯時每交回一批就更新一次。按鈕和裡面的字要一直是同一個，剛好按著或焦點在上面時才有反應。
  const halt = kit.button("停止", () => stop());
  const running = kit.row(kit.el("div"), kit.spacer(), halt);
  let drawn = "";
  const draw = () => {
    const active = now?.active?.kind === kind ? now.active : null;
    const shown = JSON.stringify([stage, check, now?.active, now?.terminal, starting, stopping]);
    // 內容沒變就不重畫，焦點才會留在按鈕上。
    if (shown === drawn) return;
    drawn = shown;
    const task = stage === "names" || stage === "text" ? stage : null;
    node.hidden = !active && task === null;
    options.onConnect?.(!active && task !== null);
    if (node.hidden) return;
    if (active) {
      const what = `Claude 正在翻${words[active.task]}，已交回 ${active.accepted} 筆`;
      running.firstElementChild!.replaceWith(kit.message("info", active.retrying ? `${what}。服務忙碌，正在等待重試…` : `${what}。`));
      const label = stopping ? "停止中…" : "停止";
      if (halt.textContent !== label) kit.setText(halt.querySelector<HTMLElement>(".t")!, label);
      halt.disabled = stopping;
      if (running.parentElement !== node) node.replaceChildren(running);
      return;
    }
    const off = { disabled: starting || taken() };
    const connect = kit.button("連接其他 Agent", () => agentDialog(kind));
    // 還不能用時也放著：按了會帶使用者做缺的那一步，才看得出這裡可以翻。
    const go = kit.button(starting ? "正在準備…" : `翻譯${words[task!]}`, () => start(task!), { tone: "primary", ...off });
    const ways = (claude: string) => kit.text(`可以在這裡用 Claude 翻${claude}、交給其他 Agent，或自己在表格裡填。`, "soft", { wrap: true });
    // 還沒問到 Claude 能不能用（要一兩秒），或問不到。
    if (check === null) return node.replaceChildren(kit.row(ways(""), kit.spacer(), connect));
    if (!check.claude) return node.replaceChildren(kit.row(go, ways("（要先安裝）"), kit.spacer(), kit.button("怎麼安裝", install), connect));
    if (check.billing === null) {
      const why = check.problem;
      return node.replaceChildren(kit.row(...(why ? [kit.message("warning", why)] : [go, ways("（要先登入）")]), kit.spacer(),
        ...(why ? [kit.button("再檢查一次", look)] : []), kit.button("登入 Claude", login, { disabled: starting }), connect));
    }
    const other = now?.active ? [kit.text("Claude 正在翻另一個分頁的，翻完或停止之後才能開始。", "soft")] : [];
    node.replaceChildren(kit.row(
      go, kit.dropdown(MODELS, model, (next) => { model = next; localStorage.setItem(MODEL_KEY, next); }, "模型："), ...other, kit.spacer(),
      kit.button("和 Claude 對話", () => talk(), off), connect));
  };

  node.hidden = true;
  void look();
  void poll();
  return Object.assign(Object.defineProperty(node, "busy", { get: busy }), {
    setStage(next: Stage) {
      stage = next;
      draw();
    },
    leave() {
      if (gone) return;
      gone = true;
      clearTimeout(timer);
      if (now?.active?.kind === kind || starting) void stopAgent().catch(() => {});
      for (const box of document.querySelectorAll<HTMLDialogElement>(".claude-terminal-box")) box.close();
    },
  }) as ClaudeControl;
}
