//! 玩家：名單、封鎖的期限、死亡紀錄，以及白名單的開關。

use super::hearing::{is_plain, is_shown};
use super::*;

impl Keeper {
    /// 在遊戲裡或主控台改過白名單、OP、封鎖時，記下來並通知視窗。
    pub(super) fn watch_lists(&mut self) {
        let touched = players::touched(&self.folder, &self.config);
        if self.touched == Some(touched) {
            return;
        }
        let mut lists = players::read(&self.folder, &self.config);
        lists.carry_over(&mut self.lists, &mut self.known);
        self.mine.retain(|(.., at)| at.elapsed() < Duration::from_secs(10));
        let before = self.timers.clone();
        for (act, who) in players::changes(&self.lists, &lists) {
            // 用名稱封鎖位址時，檔案裡只有位址，所以有一邊沒有名稱就只比種類。
            let same = |(kind, name, _): &(Kind, String, Instant)| {
                *kind == act && (name.is_empty() || who.is_empty() || name.eq_ignore_ascii_case(&who))
            };
            match self.mine.iter().position(same) {
                Some(at) => _ = self.mine.remove(at),
                None => players::record(&self.folder, act, &who, false, ""),
            }
            // 已經解除了，期限不能留給以後的封鎖。解除之後又在這裡重新封鎖的，期限是新的。
            let ours = |(kind, name, _): &(Kind, String, Instant)| *kind == Kind::Ban && name.eq_ignore_ascii_case(&who);
            let again = lists.banned.iter().any(|entry| entry.name == who) && self.mine.iter().any(ours);
            if act == Kind::Pardon && !again {
                self.timers.remove(&who.to_lowercase());
            }
        }
        if self.timers != before {
            let _ = players::set_timers(&self.folder, &self.timers);
        }
        (self.lists, self.touched) = (lists, Some(touched));
        self.revision += 1;
        self.announce();
    }

    /// 白名單的指令送出之後先不看，等 `put_back` 放回來。
    pub(super) fn watch_settings(&mut self) {
        let gate = |order: &Order| matches!(order.goal, Goal::Player { act: Act::Gate { .. }, .. });
        if !self.waiting.as_ref().is_some_and(|(order, _)| gate(order)) {
            self.keep_settings();
        }
    }

    pub(super) fn keep_settings(&mut self) {
        let file = self.folder.files(&self.config).join("server.properties");
        let at = fs::metadata(file).and_then(|file| file.modified()).ok();
        if at != self.kept_at {
            (self.kept, self.kept_at) = (settings::all(&self.folder, &self.config), at);
        }
    }

    /// 有人死了：先記在這裡，查到座標（或查不到）再寫進紀錄。
    pub(super) fn died(&mut self, text: &str) -> bool {
        let Some((key, args)) = self.sentences.read(text, &self.players) else { return false };
        let player = args[0].clone();
        // 前一次還沒查到，現在查到的會是這一次的位置，所以前一次的座標留空。
        while let Some(at) = self.dying.iter().position(|dying| dying.death.player == player) {
            if let Some(old) = self.dying.remove(at) {
                self.bury(old.death);
            }
        }
        let death = Death { time: now(), player, key, args, text: text.into(), place: None };
        // 不能放進指令的名稱查不了座標。
        if !is_plain(&death.player) {
            self.bury(death);
            return true;
        }
        self.dying.push_back(Dying { death, tries: 0, next: Instant::now() });
        self.look_for_places();
        true
    }

    pub(super) fn look_for_places(&mut self) {
        let asked = |goal: &Goal, player: &str| matches!(goal, Goal::Place(name) if name == player);
        let mut orders = vec![];
        for dying in self.dying.iter_mut().filter(|dying| dying.next <= Instant::now()) {
            let name = &dying.death.player;
            let waiting = self.waiting.as_ref().is_some_and(|(order, _)| asked(&order.goal, name));
            if waiting || self.orders.iter().any(|order| asked(&order.goal, name)) {
                continue;
            }
            dying.tries += 1;
            dying.next = Instant::now() + AGAIN;
            orders.push(Order {
                command: format!("data get entity {name} LastDeathLocation"),
                good: &["commands.data.entity.query"],
                bad: &["commands.data.get.unknown"],
                limit: REPLY,
                goal: Goal::Place(name.clone()),
            });
        }
        self.orders.extend(orders);
    }

    /// 查座標有結果了。`found` 是查到的位置。
    pub(super) fn located(&mut self, player: &str, found: Option<Place>, gone: bool) {
        let Some(at) = self.dying.iter().position(|dying| dying.death.player == player) else { return };
        // 死亡畫面上可能還查不到，重生後再試。離線了就不必再查。
        if found.is_none() && !gone && self.dying[at].tries < TRIES {
            return;
        }
        if let Some(mut dying) = self.dying.remove(at) {
            dying.death.place = found;
            self.bury(dying.death);
        }
    }

    pub(super) fn bury(&mut self, death: Death) {
        let _ = journal::append(&deaths::file(&self.folder), &death);
        self.death_count += 1;
        self.announce();
    }

    /// 限時封鎖到期了。
    pub(super) fn expire(&mut self) {
        if self.state != State::Running {
            return;
        }
        let now = now();
        let over: Vec<String> = self.timers.iter().filter(|(_, until)| **until <= now).map(|(name, _)| name.clone()).collect();
        for name in over {
            // 沒有收到確認時，等一下再試。
            self.timers.insert(name.clone(), now + 30);
            // 期限記的是小寫；離線模式的伺服器分大小寫，要用清單裡的寫法。
            let listed = self.lists.banned.iter().find(|entry| entry.name.to_lowercase() == name);
            let name = listed.map_or(name, |entry| entry.name.clone());
            self.act(Act::Pardon { name }, None, false);
        }
    }

    pub(super) fn act(&mut self, act: Act, asked: Option<(u64, u64)>, waited: bool) {
        let Some((command, good, bad)) = act.command() else { return };
        self.orders.push_back(Order { command, good, bad, limit: REPLY, goal: Goal::Player { act, asked, waited } });
    }

    /// 玩家管理的指令有結果了。
    pub(super) fn acted(&mut self, act: Act, asked: Option<(u64, u64)>, waited: bool, reply: &Reply) {
        let problem = match reply {
            Reply::Good => "",
            Reply::Bad(key) => players::explain(key),
            // 指令送出去了，但不知道結果；以伺服器的檔案為準。
            Reply::Silence => "沒有收到伺服器的確認，請看清單有沒有改變。",
        };
        let lifted = matches!((&act, reply), (Act::Pardon { .. }, Reply::Bad("commands.pardon.failed")));
        if matches!(reply, Reply::Good) || lifted {
            if !lifted {
                self.mine.push((act.kind(), act.who().into(), Instant::now()));
            }
            self.unlifted.remove(&act.who().to_lowercase());
            let before = self.timers.clone();
            match &act {
                Act::Ban { name, until: Some(until), .. } => _ = self.timers.insert(name.to_lowercase(), *until),
                Act::Ban { name, .. } | Act::Pardon { name } => _ = self.timers.remove(&name.to_lowercase()),
                _ => {}
            }
            if self.timers != before {
                let _ = players::set_timers(&self.folder, &self.timers);
                // 期限不在遊戲的檔案裡，所以要自己通知視窗。
                self.touched = None;
            }
        }
        // 限時封鎖到期時已經有人解除了：沒有要做的事，也不是失敗。
        if lifted && asked.is_none() && !waited {
            return;
        }
        // 到期的解除會一直再試，失敗只記一次，才不會把別的紀錄擠掉。
        let retried = asked.is_none() && !waited && matches!(act, Act::Pardon { .. }) && !problem.is_empty();
        if !retried || self.unlifted.insert(act.who().to_lowercase()) {
            players::record(&self.folder, act.kind(), act.who(), true, problem);
        }
        if waited {
            // 有結果的就不必再送；沒有收到確認的下次啟動再試。
            if !matches!(reply, Reply::Silence) {
                let _ = players::change_pending(&self.folder, |all| all.acts.retain(|other| *other != act));
            }
            if !problem.is_empty() {
                note(&self.folder, What::ActFailed, &format!("{}：{problem}", act.who()));
            }
            self.revision += 1;
            self.announce();
        }
        self.reply_to(asked, (!problem.is_empty()).then_some(problem));
        self.looked = Instant::now().checked_sub(LOOK).unwrap_or(self.looked);
    }

    pub(super) fn put_settings_back(&mut self) {
        let _ = settings::put_back(&self.folder, &self.config, &self.kept);
        self.kept_at = None;
        self.keep_settings();
    }

    /// `list uuids` 的名稱沒有隊伍的前後綴。
    pub(super) fn look_at_players(&mut self) {
        if self.queued(&Goal::List) {
            return;
        }
        self.orders.push_back(Order {
            command: "list uuids".into(),
            good: &["commands.list.players"],
            bad: &[],
            limit: REPLY,
            goal: Goal::List,
        });
    }

    /// `list uuids` 的回覆：最後一個參數是逗號分開的「名稱 (UUID)」。
    pub(super) fn online(&mut self, text: &str) {
        let Some(found) = self.phrases.is("commands.list.players", text) else { return };
        let bare = |one: &str| one.split_once(" (").map_or(one, |(name, _)| name).to_owned();
        let names: Vec<String> = found
            .last()
            .map(|all| all.split(", ").map(bare).filter(|name| is_shown(name)).collect())
            .unwrap_or_default();
        self.counted = true;
        if self.state == State::Stopping
            && !self.asked
            && !self.stop_after
            && self.closing.is_some_and(|since| since.elapsed() >= DOUBT)
        {
            // 還在處理指令，所以剛才說要關閉的是假的。
            (self.closing, self.stuck) = (None, false);
            self.become_(State::Running);
        }
        if names != self.players {
            self.players = names;
            self.announce();
        }
    }

    pub(super) fn can_act(&self, act: &Act) -> Result<(), String> {
        act.check()?;
        if self.state != State::Running {
            return Err("伺服器還沒啟動完成，或正在關閉。".into());
        }
        if act.command().is_none() {
            return Err("OP 的等級要在伺服器停止時才能改。".into());
        }
        Ok(())
    }
}
