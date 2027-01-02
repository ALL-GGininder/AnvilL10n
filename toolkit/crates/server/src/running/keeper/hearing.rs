//! 讀主控台：從一行內容看出狀態，並對上送出的指令。

use super::saving::waits_for_cloud;
use super::*;

impl Keeper {
    pub(super) fn output(&mut self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        let line = plain(line.trim_end_matches('\r'));
        let parsed = parse(self.core, &line);
        let level = parsed.as_ref().map(|line| line.level);
        self.spoke = Instant::now();
        if let Some(line) = parsed {
            let text = line.text.to_owned();
            match line.level {
                Level::Info => self.understand(&text),
                Level::Error => self.complain(&text),
                Level::Warn => {}
            }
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

    /// 伺服器自己的錯誤，整行相同才算；玩家打的字都不是這個等級。
    /// 模組也可能說一樣的話、照樣執行，所以馬上問一次：主執行緒死了就不會回答。
    fn complain(&mut self, text: &str) {
        match text {
            // 結束之後才收到的不算，否則等著重開時會變成正在關閉。
            _ if self.java.is_none() => return,
            // 不用問：主執行緒卡住了，遊戲馬上會自己結束。
            _ if trouble::HUNG.contains(&text) => {
                self.hung = Some(Instant::now());
                return;
            }
            trouble::DYING => {
                (self.broken, self.early) = (true, false);
                if self.state != State::Stopping {
                    self.closing_itself();
                }
            }
            UNSAVED if self.state == State::Stopping && self.unsaved.is_none() => self.unsaved = Some(Instant::now()),
            _ => return,
        }
        // 不排隊：前面的指令可能永遠不會有回覆。
        if self.probed.is_none() && self.say(&self.full("list uuids")).is_ok() {
            self.probed = Some(Instant::now());
        }
    }

    /// 從系統訊息看狀態。聊天、玩家打的指令和物品名稱裡的換行都是玩家控制得了的，
    /// 所以假冒的句子最多讓顯示不準；停止、備份和封鎖不能只憑這裡看到的就當成做好了。
    fn understand(&mut self, text: &str) {
        if self.answered(text) {
            return;
        }
        if self.probed.is_some() {
            self.online(text);
        }
        if text.len() > LONG {
            return;
        }
        // 啟動完了，現在才真的開始關閉。
        if self.early && (text.starts_with("Done (") || text == CLOSING || self.announced("commands.stop.stopping", text)) {
            (self.early, self.stuck, self.closing) = (false, false, Some(Instant::now()));
            if text.starts_with("Done (") {
                self.ready = self.closing;
            }
            if let Some(tray) = &self.tray {
                tray.set_starting(false);
            }
            self.announce();
        }
        // 遊戲改這幾項時，蓋掉了執行中存的設定。
        if REWRITES.iter().any(|key| self.announced(key, text)) {
            self.keep_settings(true);
        }
        // 不是這裡送的：備份工具可能正在複製世界，這時不能多存，這裡的備份做完也不能打開自動存檔。
        let said = |keys: [&str; 2]| keys.iter().any(|key| self.announced(key, text));
        if said(["commands.save.disabled", "commands.save.alreadyOff"]) {
            if let Some(saving) = &mut self.saving {
                saving.keep_off = true;
            }
            self.hold(true);
        } else if said(["commands.save.enabled", "commands.save.alreadyOn"]) {
            self.disturbed();
            self.hold(false);
        } else if let Some(saving) = self.saving.as_mut().filter(|_| self.phrases.is(SAVING, text).is_some()) {
            saving.began = true;
        }
        // 啟動途中說過當掉，結果還是啟動好了：是模組自己的錯誤。
        let starting = self.state == State::Starting || (self.broken && self.ready.is_none() && !self.asked);
        if starting && text.starts_with("Done (") {
            (self.broken, self.unsaved, self.probed) = (false, None, None);
            (self.closing, self.stuck) = (None, false);
            note(&self.folder, What::Ready, "");
            self.become_(State::Running);
            // 上次沒放上雲端的再試一次。
            if self.sending.is_none() && waits_for_cloud(&self.folder, &self.config) {
                self.settle();
            }
            self.ready = Some(Instant::now());
            // 接回來的、或在啟動途中就進來的人，用清單核對一次。
            self.look_at_players();
            self.keep_timers();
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
        if self.announced("commands.stop.stopping", text) && self.state != State::Stopping && self.java.is_some() {
            // 還會處理指令，所以沒有卡住。
            self.hung = None;
            self.closing_itself();
            return;
        }
        // 地圖關掉 `logAdminCommands`，或外掛自己關閉伺服器時，只有這一句。啟動途中的是啟動失敗。
        if text == CLOSING && self.state == State::Running {
            self.reason = "由遊戲裡的 OP 或外掛停止";
            self.closing_itself();
            return;
        }
        let typed = by_player(text);
        if let Some((name, _)) = text.split_once(CAME).filter(|_| !typed).and_then(|(who, _)| who.split_once('[')) {
            self.expected.push((name.into(), true, Instant::now()));
            self.somebody_came();
        }
        if let Some((name, _)) = text.split_once(WENT).filter(|(name, _)| self.players.iter().any(|other| other == name)) {
            self.expected.push((name.into(), false, Instant::now()));
        }
        for key in ["multiplayer.player.joined", "multiplayer.player.joined.renamed"] {
            let Some(found) = self.phrases.is(key, text) else { continue };
            // 認不出是誰也算有人進來過，否則不會自動備份。
            let name = found.first().filter(|name| !typed && is_plain(name)).map(|name| (*name).to_owned());
            self.somebody_came();
            // 前面可能有隊伍的字，所以不是單純的名稱都要核對。
            match name {
                Some(name) if !self.players.contains(&name) => {
                    self.players.push(name);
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
            let others = order.goal == Goal::SaveAll
                && self.phrases.has(SAVING)
                && self.saving.as_ref().is_some_and(|saving| !saving.began);
            return (!others).then_some(Reply::Good);
        }
        // 對象不是玩家的指令，主控台剛好說「沒有這位玩家」時，是別的指令打錯了名稱。
        let troubles = if order.goal.is_about_players() { &TROUBLES[..] } else { &[] };
        let bad = order.bad.iter().chain(troubles).copied().find(|key| self.phrases.is(key, text).is_some());
        // 指令寫錯時的種類很多，但最後一行一定指出錯在哪裡：「…<--[HERE]」。
        let sent = [&order.command, &self.full(&order.command)];
        let here = || self.phrases.text("command.context.here").is_some_and(|here| sent.iter().any(|sent| pointed(text, here, sent)));
        bad.or_else(|| here().then_some("command.unknown.argument")).map(Reply::Bad)
    }

    /// 查座標的回覆用顯示的名稱開頭，隊伍可以在前面加「[紅] 」，看起來就像玩家打的字。
    fn about_team(&self, order: &Order, text: &str) -> bool {
        let Goal::Place(player) = &order.goal else { return false };
        let shown = self.phrases.is("commands.data.entity.query", text).and_then(|args| args.first().copied());
        shown.and_then(|shown| deaths::in_team(shown, &self.players)).as_ref() == Some(player)
    }

    /// 回覆的內容。
    pub(super) fn heard(&mut self, goal: &Goal, reply: Reply, text: &str) {
        match goal {
            Goal::List => self.online(text),
            Goal::SaveOff if matches!(reply, Reply::Good) => {
                // 上次的備份沒有確認恢復時，是這裡停下的，不算使用者停的。
                let already = !self.autosave_off && self.phrases.is("commands.save.alreadyOff", text).is_some();
                if let Some(saving) = &mut self.saving {
                    saving.off = true;
                    // 重新來過時，上一次就是這裡停下的。
                    saving.keep_off = already && (saving.takes == 0 || saving.keep_off);
                    let keep_off = saving.keep_off;
                    self.hold(keep_off);
                }
            }
            Goal::Packs(_) | Goal::Packed { .. } => {
                if let Some(args) = self.phrases.is("commands.datapack.list.enabled.success", text) {
                    let enabled = args.last().map(|list| packs::names(list)).unwrap_or_default();
                    self.enabled.clone_from(&enabled);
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
            Goal::Player { act: Act::Gate { on }, .. } if matches!(reply, Reply::Good) => {
                let _ = self.kept.look(&self.folder, &self.config, true);
                let _ = self.kept.gate(&self.folder, &self.config, *on);
                self.revision += 1;
                self.announce();
            }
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
        self.phrases.is(key, text).is_some() || self.phrases.framed("chat.type.admin", key, text, balanced)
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
            Goal::Packed { act, asked, waited } => {
                let changed = self.enabled.contains(&act.id()) != matches!(act, packs::Act::Disable { .. });
                let problem = match reply {
                    Reply::Good if changed => "",
                    Reply::Good => "伺服器重新載入失敗，所以沒有改變。這個資料包的內容可能有錯，原因請看主控台。",
                    _ => "沒有收到伺服器的確認，請看清單有沒有改變。",
                };
                return self.pack_done(act, asked, waited, problem);
            }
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
            self.hold(false);
        }
        let Some(saving) = &mut self.saving else {
            // 備份之外只會重送 `save-on`。
            if goal == Goal::SaveOn && matches!(reply, Reply::Good) {
                (self.autosave_off, self.held) = (false, false);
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
            (Goal::SaveAll, Reply::Good) if saving.disturbed => self.save_again(),
            // 執行中改了 `level-name` 也一樣：正在跑的還是啟動時的那一個。
            (Goal::SaveAll, Reply::Good) if !stopped => self.pack(self.world.clone()),
            (Goal::SaveOff | Goal::SaveAll, reply) => {
                saving.result = Some(Err(match reply {
                    _ if saving.interrupted => INTERRUPTED.into(),
                    _ if stopped => "取消了".into(),
                    Reply::Bad(_) => "伺服器說沒有存檔成功，磁碟空間可能不夠".into(),
                    _ => "伺服器沒有確認存檔".into(),
                }));
                self.wrap_up();
            }
            (Goal::SaveOn, reply) => {
                self.autosave_off = !matches!(reply, Reply::Good);
                self.held &= self.autosave_off;
                // 備份開始之前重送的，不是這次備份的最後一步。
                if saving.result.is_some() {
                    self.saved();
                }
            }
            _ => {}
        }
    }
}

/// 可以放進指令的玩家名稱。手機版的玩家用 `.` 開頭。
pub(super) fn is_plain(name: &str) -> bool {
    let plain = name.strip_prefix('.').unwrap_or(name);
    !plain.is_empty() && name.len() <= 16 && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// 可以顯示的玩家名稱，比 [`is_plain`] 寬；不能放進指令。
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
