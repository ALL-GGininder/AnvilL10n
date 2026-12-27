// 第一次關閉視窗時，如果伺服器還在執行，說明它會留在背景，也可以先停止再關閉。
import { Channel } from "@tauri-apps/api/core";
import { type ServerHeard, askServer, leaveServer, openServer, serverList } from "../../api";
import * as kit from "../../kit";
import { reasonOf } from "./words";

const NOTICED = "servers-background-noticed";
/** 停止時多久看一次（毫秒）。 */
const LOOK_MS = 500;

/**
 * 傳回 `true` 代表已經顯示說明，由它決定什麼時候呼叫 `leave`；`false` 是沒有要說的，可以繼續關閉。
 */
export async function askBeforeClosing(leave: () => void, stay: () => void): Promise<boolean> {
  if (localStorage.getItem(NOTICED)) return false;
  // 正在關閉、只剩放上雲端的，在背景會自己做完；再要求停止反而會取消。
  const look = async () => (await serverList()).filter(({ condition, status }) => condition === "kept" && !(status?.state === "stopping" && status.sending));
  const running = await look();
  if (!running.length) return false;
  const names = running.map((card) => `「${card.name}」`).join("、");
  const problem = kit.message("info", "");
  problem.hidden = true;
  let [answered, closed] = [false, false];
  const say = (kind: kit.MessageKind, words: string) => {
    problem.hidden = false;
    problem.className = `kit-message kit-${kind}`;
    problem.replaceChildren(...kit.message(kind, words).childNodes);
  };
  const stop = async () => {
    // 伺服器可能一直停不下來，要能回去看原因。
    kit.setActions(box, [kit.button("先不關閉", () => box.close())]);
    say("info", "正在存檔並停止伺服器…");
    const links: number[] = [];
    try {
      // 看說明的時候可能有的已經停了，所以重新看一次；一個連不上，其他的照樣要停。
      let reason = "";
      for (const { id, name } of await look()) {
        try {
          const link = await openServer(id, "0", 0, new Channel<ServerHeard>());
          links.push(link);
          await askServer(link, { do: "stop", id: 1 });
        } catch (error) { reason = `「${name}」${reasonOf(error)}`; }
      }
      // 剛好在這時停好的也會連不上，要看現在還有沒有在執行。
      if (reason && (await look()).length) throw reason;
      while (!closed && (await look()).length) await new Promise((done) => setTimeout(done, LOOK_MS));
      // 等的時候按 Esc 收掉說明，就是不關閉了。
      if (!closed) leave();
    } catch (error) {
      say("error", `沒有停止：${reasonOf(error)}`);
      kit.setActions(box, [kit.button("取消", () => box.close())]);
    } finally {
      // 視窗可能還開著，為了停止開的連線要收掉。
      links.forEach((link) => void leaveServer(link));
    }
  };
  const box: HTMLDialogElement = kit.dialog({
    title: "伺服器還在執行", calm: true,
    body: [
      kit.text(`關掉 AnvilKit 之後，${names} 會繼續在背景執行，朋友照樣可以玩。`, "normal", { wrap: true }),
      kit.text("要停止時，再打開 AnvilKit，或在工作列右下角的 AnvilKit 圖示按右鍵。這個說明只出現一次。", "soft", { wrap: true }),
      problem,
    ],
    actions: [
      kit.button("取消", () => box.close()),
      kit.button("停止再關閉", () => void stop()),
      kit.button("讓它繼續", () => { answered = true; localStorage.setItem(NOTICED, "1"); leave(); }, { tone: "primary" }),
    ],
    onClose: () => {
      closed = true;
      if (!answered) stay();
    },
  });
  return true;
}
