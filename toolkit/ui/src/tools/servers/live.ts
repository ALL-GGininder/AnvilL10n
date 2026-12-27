// 和保管程序的連線：狀態、主控台、送出要求。斷線後可以從上次收到的那一行接下去。
import { Channel } from "@tauri-apps/api/core";
import { type ServerAsk, type ServerHeard, type ServerLine, type ServerStatus, askServer, leaveServer, openServer } from "../../api";
import { reasonOf } from "./words";

/** 主控台留多少行，和保管程序相同。 */
const LINES = 2000;

export interface Live {
  /** 沒有連線時是 `null`。 */
  readonly status: ServerStatus | null;
  readonly lines: ServerLine[];
  readonly connected: boolean;
  /** 一直連不上的原因；連上了，或只有一次沒連上時是 `null`。 */
  readonly trouble: string | null;
  /** 連上去；已經連著或正在連就不做事。 */
  open(): Promise<void>;
  close(): void;
  /** 送出一個要求，做到了才回來；沒做到時丟出原因。 */
  ask(make: (id: number) => ServerAsk): Promise<void>;
  /** 狀態變了或斷線。 */
  onStatus(listener: () => void): void;
  /** 主控台有新的內容；`all` 是要全部重畫（換了一次執行）。 */
  onLines(listener: (added: ServerLine[], all: boolean) => void): void;
  /** 伺服器說啟用了哪些資料包。 */
  onPacks(listener: (enabled: string[]) => void): void;
}

export function live(id: string): Live {
  let link: number | null = null;
  let opening = false;
  let closed = false;
  let status: ServerStatus | null = null;
  let lines: ServerLine[] = [];
  let [run, after] = ["0", 0];
  let asked = 0;
  /** 連續幾次連不上，和最後一次的原因。 */
  let [failures, why] = [0, ""];
  const waiting = new Map<number, { done(): void; failed(reason: string): void }>();
  const changed: (() => void)[] = [];
  const packed: ((enabled: string[]) => void)[] = [];
  const written: ((added: ServerLine[], all: boolean) => void)[] = [];

  /** 一次收到很多行時合在一起畫，畫面才不會卡住。 */
  let fresh: ServerLine[] = [];
  let [drawing, all] = [false, false];
  const draw = () => {
    if (drawing) return;
    drawing = true;
    requestAnimationFrame(() => {
      const [added, whole] = [fresh, all];
      [drawing, fresh, all] = [false, [], false];
      written.forEach((listener) => listener(added, whole));
    });
  };

  /** 離開時還有要求在等回答，就等回答了才斷線，否則永遠不知道結果。 */
  const hangUp = () => {
    if (!closed || waiting.size || link === null) return;
    void leaveServer(link);
    link = null;
  };
  const lost = () => {
    [link, status] = [null, null];
    waiting.forEach(({ failed }) => failed("和伺服器的連線中斷了。"));
    waiting.clear();
    if (!closed) changed.forEach((listener) => listener());
  };
  const hear = (heard: Exclude<ServerHeard, "gone">) => {
    if (closed && !("told" in heard && heard.told.is === "answer")) return;
    if ("run" in heard) {
      if (heard.run !== run) {
        // 另一次執行：編號重新開始，舊的內容不要混在一起。
        [run, after, lines, fresh, all] = [heard.run, 0, [], [], true];
        draw();
      }
      return;
    }
    const { told } = heard;
    if (told.is === "state") {
      const { is: _, ...next } = told;
      status = next;
      changed.forEach((listener) => listener());
    } else if (told.is === "lines") {
      const added = told.lines.filter((line) => line.number > after);
      if (!added.length) return;
      after = added.at(-1)!.number;
      lines = [...lines, ...added].slice(-LINES);
      fresh = [...fresh, ...added].slice(-LINES);
      draw();
    } else if (told.is === "packs") {
      packed.forEach((listener) => listener(told.enabled));
    } else {
      const answer = waiting.get(told.id);
      waiting.delete(told.id);
      if (told.error === null) answer?.done();
      else answer?.failed(told.error);
      hangUp();
    }
  };

  return {
    get status() { return status; },
    get lines() { return lines; },
    get connected() { return link !== null && !closed; },
    get trouble() { return failures > 1 ? why : null; },
    async open() {
      if (closed || opening || link !== null) return;
      opening = true;
      try {
        const out = new Channel<ServerHeard>();
        // 斷線的通知可能比編號先到，每一條連線各自記住。
        let [gone, next] = [false, null as number | null];
        out.onmessage = (heard) => {
          if (heard !== "gone") return hear(heard);
          gone = true;
          if (next !== null && next === link) lost();
        };
        next = await openServer(id, run, after, out);
        failures = 0;
        if (closed || gone) void leaveServer(next);
        else link = next;
        if (gone && !closed) lost();
      } catch (error) {
        // 只有一次可能是剛好停止了，由呼叫的一方再看一次狀態；一直這樣才說明。
        why = reasonOf(error);
        if (++failures === 2 && !closed) changed.forEach((listener) => listener());
      } finally { opening = false; }
    },
    close() {
      closed = true;
      hangUp();
    },
    ask(make) {
      const now = closed ? null : link;
      if (now === null) return Promise.reject("和伺服器沒有連線。");
      const number = ++asked;
      return new Promise<void>((done, failed) => {
        waiting.set(number, { done, failed });
        askServer(now, make(number)).catch((error) => {
          waiting.delete(number);
          failed(error);
          hangUp();
        });
      });
    },
    onStatus(listener) { changed.push(listener); },
    onLines(listener) { written.push(listener); },
    onPacks(listener) { packed.push(listener); },
  };
}
