//! stdin 的每一行先檢查讀不讀得懂，再交給 rmcp。
//!
//! rmcp 會默默丟掉不是 JSON 的訊息，內容不對的訊息則回覆錯誤但不附 `id`。
//! 這兩種情況用戶端都對不上是哪一個請求，只能一直等，所以在這裡先回覆原因。

use std::io;

use rmcp::RoleServer;
use rmcp::model::{ErrorCode, ErrorData, RequestId, ServerJsonRpcMessage};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::transport::async_rw::{AsyncRwTransport, DEFAULT_MAX_LINE_LENGTH};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::error::Category;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinSet;

/// 檢查過的 stdio 連線。
pub struct Checked<W: AsyncWrite> {
    inner: AsyncRwTransport<RoleServer, DuplexStream, W>,
    /// 讀不懂的訊息該回覆的內容。
    refused: UnboundedReceiver<ServerJsonRpcMessage>,
    /// 正在寫出的回覆。`receive` 隨時可能被中斷，所以不能在裡面等它寫完。
    replies: JoinSet<io::Result<()>>,
}

impl<W: AsyncWrite + Send + Unpin + 'static> Checked<W> {
    pub fn new(read: impl AsyncRead + Send + Unpin + 'static, write: W) -> Self {
        let (good, inner) = duplex(1 << 16);
        let (sender, refused) = unbounded_channel();
        tokio::spawn(sort(read, good, sender));
        Self { inner: AsyncRwTransport::new(inner, write), refused, replies: JoinSet::new() }
    }
}

impl<W: AsyncWrite + Send + Unpin + 'static> Transport<RoleServer> for Checked<W> {
    type Error = io::Error;

    fn send(&mut self, message: TxJsonRpcMessage<RoleServer>) -> impl Future<Output = io::Result<()>> + Send + 'static {
        self.inner.send(message)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        loop {
            while self.replies.try_join_next().is_some() {}
            tokio::select! {
                biased;
                Some(reply) = self.refused.recv() => {
                    self.replies.spawn(self.inner.send(reply));
                }
                message = self.inner.receive() => return message,
            }
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        while let Ok(reply) = self.refused.try_recv() {
            self.replies.spawn(self.inner.send(reply));
        }
        while self.replies.join_next().await.is_some() {}
        self.inner.close().await
    }
}

/// 讀得懂的行原樣轉交，讀不懂的行改成回覆。讀到結尾或另一端關閉為止。
async fn sort(read: impl AsyncRead + Unpin, mut good: DuplexStream, refused: UnboundedSender<ServerJsonRpcMessage>) {
    let mut read = BufReader::new(read);
    let mut middle = false;
    loop {
        // 太長的一行分段轉交，由 rmcp 拒絕。
        let mut line = Vec::new();
        let limit = DEFAULT_MAX_LINE_LENGTH as u64;
        if !matches!((&mut read).take(limit).read_until(b'\n', &mut line).await, Ok(1..)) {
            return;
        }
        let ended = line.ends_with(b"\n");
        let refusal = if ended && !middle { refuse(&line) } else { None };
        middle = !ended;
        let sent = match refusal {
            Some(reply) => refused.send(reply).is_ok(),
            None => good.write_all(&line).await.is_ok(),
        };
        if !sent {
            return;
        }
    }
}

/// 這一行讀不懂時要回覆的錯誤；讀得懂，或應該由 rmcp 處理時是 `None`。
fn refuse(line: &[u8]) -> Option<ServerJsonRpcMessage> {
    /// 只看這兩項，其他內容有錯也沒關係。
    #[derive(Deserialize)]
    struct Head {
        id: Option<RequestId>,
        method: Option<IgnoredAny>,
    }

    let line = line.trim_ascii();
    let line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    let error = serde_json::from_slice::<RxJsonRpcMessage<RoleServer>>(line).err()?;
    // serde 也會把清單讀成結構，所以先確認是物件。
    let head = line.starts_with(b"{").then(|| serde_json::from_slice::<Head>(line).ok()).flatten();
    // 用戶端的回覆不必再回覆。
    if head.as_ref().is_some_and(|head| head.id.is_some() && head.method.is_none()) {
        return None;
    }
    let id = head.and_then(|head| head.id);
    let error = if matches!(error.classify(), Category::Data | Category::Io) {
        // 沒有 `id` 的由 rmcp 處理：有些通知要忽略，不能回覆。
        id.as_ref()?;
        let message = format!("這個請求的內容不對，沒有執行：{error}。請修正後再送一次。");
        ErrorData::new(ErrorCode::INVALID_PARAMS, message, None)
    } else {
        let message = format!(
            "這一則訊息不是正確的 JSON，沒有執行：{error}。請修正後再送一次。\
             常見的原因：表情符號被切成一半，只剩下 \\ud83d 之類的半個字元；數字太大；或文字不是 UTF-8。"
        );
        ErrorData::new(ErrorCode::PARSE_ERROR, message, None)
    };
    Some(ServerJsonRpcMessage::error(error, id))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn reply(line: &[u8]) -> Option<Value> {
        refuse(line).map(|reply| serde_json::to_value(reply).unwrap())
    }

    #[test]
    fn unreadable_requests_are_answered_with_their_id() {
        let call = |id: &str, text: &str| {
            format!(r#"{{"jsonrpc":"2.0","method":"tools/call","params":{{"name":"x","arguments":{{"a":{text}}}}},"id":{id}}}"#)
                .into_bytes()
        };
        assert_eq!(reply(&call("1", r#""\ud83d\ude00""#)), None);
        let mut latin = call("6", "\"?\"");
        let at = latin.iter().position(|b| *b == b'?').unwrap();
        latin[at] = 0xff;
        let deep = format!("{}1{}", "[".repeat(300), "]".repeat(300));
        for (line, id) in [
            (call("2", r#""x\ud83d""#), json!(2)),
            (call("3", r#""\ude00""#), json!(3)),
            (call("\"四\"", r#""\ud83dx""#), json!("四")),
            (call("5", "1e999"), json!(5)),
            (latin, json!(6)),
            (call("7", &deep), json!(7)),
        ] {
            let reply = reply(&line).unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&line)));
            assert_eq!((&reply["id"], &reply["error"]["code"]), (&id, &json!(-32700)), "{reply}");
            assert!(reply["error"]["message"].as_str().unwrap().contains("請修正後再送一次"));
        }
        // 內容不對的請求也要對得上。
        let shape = reply(br#"{"id":8,"method":"tools/call","params":{"name":"x"}}"#).unwrap();
        assert_eq!((&shape["id"], &shape["error"]["code"]), (&json!(8), &json!(-32602)));
    }

    #[test]
    fn lines_without_an_id_are_answered_only_when_they_are_not_json() {
        for line in [&b"not json\n"[..], b"\xff\xfe\n", b"{\"id\":1,\"a\":NaN}"] {
            let reply = reply(line).unwrap();
            assert_eq!((reply.get("id"), &reply["error"]["code"]), (None, &json!(-32700)), "{reply}");
        }
        for line in [
            &b"\r\n"[..],
            b"\xEF\xBB\xBF{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
            b"{\"jsonrpc\":\"2.0\",\"method\":\"$/other\"}\n",
            b"[1,2]\n",
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"a\":\"\\ud83d\"}}\n",
        ] {
            assert_eq!(reply(line), None, "{}", String::from_utf8_lossy(line));
        }
    }
}
