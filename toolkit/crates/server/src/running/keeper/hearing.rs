//! 讀主控台：從一行內容看出狀態，並對上送出的指令。

use super::saving::waits_for_cloud;
use super::*;

impl Keeper {
    pub(super) fn output(&mut self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        let line = plain(line.trim_end_matches('\r'));
        let parsed = parse(self.core, &line);
        let level = parsed.as_ref().map(|line| line.level);
        if let Some(line) = parsed.filter(|line| line.level == Level::Info) {
            let text = line.text.to_owned();
            self.understand(&text);
        }
        let mut line = line.into_owned();
        line.truncate(line.floor_char_boundary(WIDTH));
        self.number += 1;
        self.bytes += line.len();
        self.lines.push_back(Shown { number: self.number, level, text: line });
        while self.lines.len() > LINES || self.bytes > BYTES {
            let Some(old) = self.lines.pop_front() else { break };
            self.bytes -= old.text.len();
        }
    }

    /// 從系統訊息看狀態。聊天、玩家打的指令和物品名稱裡的換行都是玩家控制得了的，
    /// 所以假冒的句子最多讓顯示不準；停止、備份和封鎖不能只憑這裡看到的就當成做好了。
    fn understand(&mut self, text: &str) {
        if self.answered(text) {
            return;
        }
        // 遊戲改白名單的開關時，蓋掉了執行中存的設定。
        if self.announced("commands.whitelist.enabled", text) || self.announced("commands.whitelist.disabled", text) {
            self.put_settings_back();
        }
        // 不是這裡送的：備份工具可能正在複製世界，這時不能多存。
        if self.slow {
            let said = |keys: [&str; 2]| keys.iter().any(|key| self.announced(key, text));
            if said(["commands.save.disabled", "commands.save.alreadyOff"]) {
                self.held = true;
            } else if said(["commands.save.enabled", "commands.save.alreadyOn"]) {
                self.held = false;
            }
        }
        if self.state == State::Stopping && self.ready.is_none() && text.starts_with("Done (") {
            // 啟動途中就要它停止：現在才開始存檔，時間從這裡算。
            (self.ready, self.closing) = (Some(Instant::now()), Some(Instant::now()));
            if let Some(tray) = &self.tray {
                tray.set_starting(false);
            }
            return;
        }
        if self.state == State::Starting && text.starts_with("Done (") {
            note(&self.folder, What::Ready, "");
            self.become_(State::Running);
            // 上次沒放上雲端的再試一次。
            if self.sending.is_none() && waits_for_cloud(&self.folder, &self.config) {
                self.settle();
            }
            self.ready = Some(Instant::now());
            // 接回來的、或在啟動途中就進來的人，用清單核對一次。
            self.look_at_players();
            self.timers = players::timers(&self.folder);
            // 先讀一次清單，之後的改變才分得出是誰做的。
            self.watch_lists();
            for act in std::mem::take(&mut self.waiting_acts) {
                self.act(act, None, true);
            }
            for act in players::pending_packs(&self.folder) {
                self.change_pack(act, None, true);
            }
            self.set_difficulty();
            if self.config.previous.take().is_some() {
                // 舊的檔案刪不掉也沒關係，只是多占空間。
                let _ = upgrade::settled(&self.folder);
            }
            return;
        }
        if self.announced("commands.stop.stopping", text) && self.state != State::Stopping {
            // 世界要開始存檔了，這時壓縮的備份不可靠。
            if let Some(saving) = &mut self.saving {
                saving.interrupted = true;
                saving.cancel.now();
            }
            self.stopping();
            return;
        }
        let typed = by_player(text);
        for key in ["multiplayer.player.joined", "multiplayer.player.joined.renamed"] {
            let Some(found) = self.phrases.is(key, text) else { continue };
            // 認不出是誰也算有人進來過，否則不會自動備份。
            if !std::mem::replace(&mut self.dirty, true) {
                self.remember_change();
            }
            match found.first().filter(|name| !typed && is_shown(name)) {
                Some(name) if !self.players.iter().any(|other| other == name) => {
                    self.players.push((*name).to_owned());
                    self.announce();
                }
                Some(_) => {}
                None => self.recount = true,
            }
            return;
        }
        if self.died(text) {
            return;
        }
        if let Some(name) = self
            .phrases
            .is("multiplayer.player.left", text)
            .and_then(|found| found.first().map(|name| (*name).to_owned()))
        {
            let before = self.players.len();
            self.players.retain(|other| *other != name);
            if self.players.len() != before {
                self.announce();
            } else {
                self.recount = true;
            }
        }
    }

    /// 這一句是不是正在等的回覆。先送出的先回答，所以逾時的先比對。
    pub(super) fn answered(&mut self, text: &str) -> bool {
        let late = self.late.iter().enumerate().find_map(|(at, (order, _))| Some((at, self.reply(order, text)?)));
        if let Some((at, reply)) = late {
            if let Some((order, _)) = self.late.remove(at) {
                self.replied_late(order.goal, reply, text);
            }
            return true;
        }
        let Some(reply) = self.waiting.as_ref().and_then(|(order, _)| self.reply(order, text)) else { return false };
        let Some((order, _)) = self.waiting.take() else { return false };
        if matches!(reply, Reply::Good) {
            // 指令依序執行，所以更早的不會再有回覆了。
            self.late.clear();
        }
        self.heard(&order.goal, reply, text);
        self.replied(order.goal, reply);
        true
    }

    fn reply(&self, order: &Order, text: &str) -> Option<Reply> {
        if by_player(text) && !self.about_team(order, text) {
            return None;
        }
        let good = |key: &&str| self.phrases.is(key, text).is_some_and(|args| order.goal.fits(key, &args));
        if order.good.iter().any(good) {
            return Some(Reply::Good);
        }
        let bad = order.bad.iter().chain(&TROUBLES).copied().find(|key| self.phrases.is(key, text).is_some());
        // 指令寫錯時的種類很多，但最後一行一定指出錯在哪裡：「…<--[HERE]」。
        let here = || self.phrases.text("command.context.here").is_some_and(|here| pointed(text, here, &order.command));
        bad.or_else(|| here().then_some("command.unknown.argument")).map(Reply::Bad)
    }

    /// 查座標的回覆用顯示的名稱開頭，隊伍可以在前面加「[紅] 」，看起來就像玩家打的字。
    fn about_team(&self, order: &Order, text: &str) -> bool {
        let Goal::Place(player) = &order.goal else { return false };
        let shown = self.phrases.is("commands.data.entity.query", text).and_then(|args| args.first().copied());
        shown.and_then(|shown| deaths::in_team(shown, &self.players)).as_ref() == Some(player)
    }

    /// 回覆的內容。
    fn heard(&mut self, goal: &Goal, reply: Reply, text: &str) {
        match goal {
            Goal::List => self.online(text),
            Goal::Packs(_) => {
                if let Some(args) = self.phrases.is("commands.datapack.list.enabled.success", text) {
                    let enabled = args.last().map(|list| packs::names(list)).unwrap_or_default();
                    self.broadcast(&encode(&Tell::Packs { enabled }), false);
                }
            }
            Goal::Place(player) => {
                let found =
                    self.phrases.is("commands.data.entity.query", text).and_then(|args| deaths::place(args.last()?));
                let gone =
                    matches!(reply, Reply::Bad("argument.entity.notfound.entity" | "argument.entity.notfound.player"));
                self.located(player, found, gone);
            }
            Goal::Player { act: Act::Gate { .. }, .. } if matches!(reply, Reply::Good) => self.put_settings_back(),
            _ => {}
        }
    }

    /// 已經回答過「沒有收到確認」的，現在知道結果了：補上紀錄和期限。
    fn replied_late(&mut self, goal: Goal, reply: Reply, text: &str) {
        self.heard(&goal, reply, text);
        match goal {
            Goal::Player { act, waited, .. } => self.acted(act, None, waited, &reply),
            // 調整順序的第一步已經停用了，後面的要接著做。
            Goal::Pack { act, rest, waited, undoing, .. } if matches!(reply, Reply::Good) => {
                self.packed(act, rest, None, waited, undoing, &reply)
            }
            Goal::Difficulty { .. } => self.replied(goal, reply),
            Goal::SaveOn if self.saving.is_none() => self.replied(goal, reply),
            // 備份已經當成沒有做成了。
            _ => {}
        }
    }

    /// 主控台說了這一句，或是玩家在遊戲裡做的：「[名稱: 這一句]」。
    fn announced(&self, key: &str, text: &str) -> bool {
        self.phrases.is(key, text).is_some()
            || self.phrases.is("chat.type.admin", text).is_some_and(
                |args| matches!(args[..], [who, said] if balanced(who) && self.phrases.is(key, said).is_some()),
            )
    }

    pub(super) fn replied(&mut self, goal: Goal, reply: Reply) {
        let goal = match goal {
            Goal::List | Goal::Save => return,
            Goal::Difficulty { last } => {
                // 沒有收到回覆就留著，下次啟動再送。
                if last && matches!(reply, Reply::Good) {
                    let _ = players::set_pending_difficulty(&self.folder, None);
                }
                return;
            }
            // 有回覆的在 `understand` 處理過了；這裡只剩沒有回覆的。
            Goal::Place(player) => {
                if matches!(reply, Reply::Silence) {
                    self.located(&player, None, false);
                }
                return;
            }
            Goal::Player { act, asked, waited } => return self.acted(act, asked, waited, &reply),
            Goal::Packs(asked) => {
                let problem = matches!(reply, Reply::Silence).then_some("沒有收到伺服器的回答。");
                return self.reply_to(asked, problem);
            }
            Goal::Pack { act, rest, asked, waited, undoing } => return self.packed(act, rest, asked, waited, undoing, &reply),
            Goal::Deliver { who, asked } => {
                let problem = match &reply {
                    Reply::Good => "",
                    Reply::Bad(key) => deliver::explain(key),
                    Reply::Silence => "沒有收到伺服器的確認，請到遊戲裡或主控台看看。",
                };
                players::record(&self.folder, Kind::Deliver, &who, true, problem);
                return self.reply_to(Some(asked), (!problem.is_empty()).then_some(problem));
            }
            other => other,
        };
        if goal == Goal::SaveOn && matches!(reply, Reply::Good) {
            // 不管之前是誰停下來的，現在確定會自動存檔了。
            self.held = false;
        }
        let Some(saving) = &mut self.saving else {
            // 備份之外只會重送 `save-on`。
            if goal == Goal::SaveOn && matches!(reply, Reply::Good) {
                self.autosave_off = false;
                self.announce();
            }
            return;
        };
        let stopped = saving.cancel.is();
        match (goal, reply) {
            (Goal::SaveOff, Reply::Good) if !stopped => self.orders.push_back(Order {
                command: "save-all flush".into(),
                good: &["commands.save.success"],
                bad: &["commands.save.failed"],
                limit: FLUSH,
                goal: Goal::SaveAll,
            }),
            (Goal::SaveAll, Reply::Good) if !stopped => self.pack(world(&self.folder, &self.config)),
            (Goal::SaveOff | Goal::SaveAll, reply) => {
                saving.result = Some(Err(match reply {
                    _ if saving.interrupted => INTERRUPTED.into(),
                    _ if stopped => "取消了".into(),
                    Reply::Bad(_) => "伺服器說沒有存檔成功，磁碟空間可能不夠".into(),
                    _ => "伺服器沒有確認存檔".into(),
                }));
                self.order_save_on();
            }
            (Goal::SaveOn, reply) => {
                self.autosave_off = !matches!(reply, Reply::Good);
                // 備份開始之前重送的，不是這次備份的最後一步。
                if saving.result.is_some() {
                    self.saved();
                }
            }
            _ => {}
        }
    }
}

/// 可以放進指令的玩家名稱。
pub(super) fn is_plain(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 可以顯示的玩家名稱。手機版的玩家用 `.` 開頭，所以比 [`is_plain`] 寬；不能放進指令。
pub(super) fn is_shown(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && !name.chars().any(|c| c.is_whitespace() || c.is_control() || "<>[]".contains(c))
}

/// 方括號成對，才是「[名稱: …]」裡的名稱。「[Not Secure] <名稱> …」是聊天，切出來的不成對。
fn balanced(name: &str) -> bool {
    let depth = name.chars().try_fold(0u32, |depth, c| match c {
        '[' => Some(depth + 1),
        ']' => depth.checked_sub(1),
        _ => Some(depth),
    });
    depth == Some(0)
}

/// 這一行指出錯在 `command` 的哪裡。遊戲只顯示錯誤前面的 10 個字，更長時用「...」開頭。
pub(super) fn pointed(text: &str, here: &str, command: &str) -> bool {
    let Some(shown) = text.strip_suffix(here).filter(|shown| !here.is_empty() && !shown.is_empty()) else {
        return false;
    };
    match shown.strip_prefix("...") {
        Some(shown) => !shown.is_empty() && command.contains(shown),
        None => command.starts_with(shown),
    }
}

/// 語言檔從 `server.jar` 讀一次就存起來，之後不必再打開幾十 MB 的 jar。
pub(super) fn phrases(folder: &Folder, jar: &std::path::Path) -> Phrases {
    let wanted = |key: &str| {
        ["multiplayer.player.", "commands.", "command.", "argument.", "death.", "chat.type.admin"]
            .iter()
            .any(|start| key.starts_with(start))
    };
    let read = |text: &[u8]| {
        Phrases::read(text, wanted)
            .ok()
            .filter(|all| ["commands.save.success", "multiplayer.player.joined"].iter().all(|key| all.has(key)))
    };
    let cache = folder.lang_file();
    // 存起來的壞掉時，從 jar 重讀。
    if let Some(all) = fs::read(&cache).ok().and_then(|text| read(&text)) {
        return all;
    }
    let Ok(text) = lang::read(jar) else { return Phrases::default() };
    let all = read(&text);
    if all.is_some() {
        let _ = write_file(&cache, &text);
    }
    // 讀不到時主控台照樣能用，只是看不出玩家。
    all.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_mistakes_are_pointed_out() {
        let command = "execute at Alex run give x";
        let is = |text: &str| pointed(text, "<--[HERE]", command);
        for ours in [
            "...un give x<--[HERE]",
            "...at Alex run give x<--[HERE]",
            "execute at Alex run give x<--[HERE]",
            "execute at<--[HERE]",
        ] {
            assert!(is(ours), "{ours}");
        }
        for other in [
            "<--[HERE]",
            "...<--[HERE]",
            "...whitelist<--[HERE]",
            "Alex issued server command: /execute at<--[HERE]",
            "execute at",
            "at Alex<--[HERE]",
        ] {
            assert!(!is(other), "{other}");
        }
        assert!(!pointed("execute", "", command));
    }

    #[test]
    fn brackets_come_in_pairs() {
        for name in ["Alex", "[紅] Alex", "Alex [a[b]]"] {
            assert!(balanced(name), "{name}");
        }
        for name in ["Not Secure] <Alex> x", "a] [b", "[a"] {
            assert!(!balanced(name), "{name}");
        }
    }
}
