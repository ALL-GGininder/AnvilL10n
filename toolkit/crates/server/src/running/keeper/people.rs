//! 玩家：名單、封鎖的期限、死亡紀錄，以及白名單的開關。

use super::hearing::{is_plain, is_shown};
use super::*;

impl Keeper {
    /// 在遊戲裡或主控台改過白名單、OP、封鎖時，記下來並通知視窗。
    pub(super) fn watch_lists(&mut self) {
        // 自己送的還在等回覆：檔案可能已經改了，這時看會以為是別人做的，之後又記一筆。
        if self.waiting.as_ref().is_some_and(|(order, _)| matches!(order.goal, Goal::Player { .. })) {
            return;
        }
        let touched = players::touched(&self.folder, &self.config);
        if self.touched == Some(touched) {
            return;
        }
        let mut lists = players::read(&self.folder, &self.config);
        lists.carry_over(&mut self.lists, &mut self.known);
        self.mine.retain(|(.., at)| at.elapsed() < Duration::from_secs(10));
        let mut done = Vec::<Done>::new();
        let mut many = Vec::<(Kind, usize)>::new();
        for (act, who) in players::changes(&self.lists, &lists) {
            // 用名稱封鎖位址時，檔案裡只有位址，所以有一邊沒有名稱就只比種類。
            let same = |(kind, name, _): &(Kind, String, Instant)| {
                *kind == act && (name.is_empty() || who.is_empty() || name.eq_ignore_ascii_case(&who))
            };
            match self.mine.iter().position(same) {
                Some(at) => _ = self.mine.remove(at),
                None => {
                    match many.iter_mut().find(|(kind, _)| *kind == act) {
                        Some((_, count)) => *count += 1,
                        None => many.push((act, 1)),
                    }
                    done.push(Done { time: now(), act, who: who.clone(), here: false, problem: String::new() });
                }
            }
        }
        many.retain(|(_, count)| *count > MANY);
        done.retain(|one| many.iter().all(|(kind, _)| *kind != one.act));
        done.extend(many.iter().map(|(act, count)| Done { time: now(), act: *act, who: format!("一共 {count} 筆"), here: false, problem: String::new() }));
        if !done.is_empty() {
            let _ = journal::append_all(&players::history(&self.folder), &done);
        }
        // 已經解除了，期限不能留給以後的封鎖。整個讀不懂時不能當成都解除了。
        if !lists.broken.iter().any(|broken| broken.file == "banned-players.json" && broken.index.is_none()) {
            players::match_bans(&mut self.timers, &lists.banned);
            self.lifting.retain(|ban, _| self.timers.contains_key(ban));
        }
        // 別的程式正在使用而讀不到的，之後不會再改變，所以下一秒自己再看；剛改過的也再看一次。
        let settled = touched.iter().flatten().all(|at| is_settled(*at));
        self.touched = (!lists.busy && settled).then_some(touched);
        if lists != self.lists {
            self.lists = lists;
            self.revision += 1;
            self.announce();
        }
    }

    /// 把期限寫進檔案。讀不到或寫不進去時（例如防毒軟體正在看），由 [`Self::tick`] 再試。
    pub(super) fn keep_timers(&mut self) {
        if self.timers_saved.is_none() {
            let Ok(old) = players::read_timers(&self.folder) else { return };
            for (ban, until) in &old {
                self.timers.entry(ban.clone()).or_insert(*until);
            }
            // 還要和清單核對。
            (self.timers_saved, self.touched) = (Some(old), None);
        }
        if self.timers_saved.as_ref() != Some(&self.timers) && players::set_timers(&self.folder, &self.timers).is_ok() {
            self.timers_saved = Some(self.timers.clone());
        }
    }

    /// 白名單的指令送出之後先不看，等它的回覆，見 [`Self::heard`]。
    pub(super) fn watch_settings(&mut self) {
        let gate = |order: &Order| matches!(order.goal, Goal::Player { act: Act::Gate { .. }, .. });
        if !self.waiting.as_ref().is_some_and(|(order, _)| gate(order)) {
            self.keep_settings(false);
        }
    }

    /// `by_game` 是主控台說遊戲剛改了設定。這一句可能是假的，所以做了什麼以檔案為準。
    pub(super) fn keep_settings(&mut self, by_game: bool) {
        let before = self.kept.whitelist();
        // 剛好讀不到時，下一秒再看。
        let _ = self.kept.look(&self.folder, &self.config, by_game);
        if let (Some(before), Some(now)) = (before, self.kept.whitelist())
            && before != now
        {
            players::record(&self.folder, if now { Kind::GateOn } else { Kind::GateOff }, "", false, "");
            // 玩家頁要換成現在的樣子。
            self.revision += 1;
            self.announce();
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
        let over = |ban: &String, until: u64| until <= now && self.lifting.get(ban).is_none_or(|next| *next <= now);
        let over: Vec<String> = self.timers.iter().filter(|(ban, until)| over(ban, **until)).map(|(ban, _)| ban.clone()).collect();
        for ban in over {
            // 清單現在讀不到的話，等讀到了再放。
            let Some(entry) = self.lists.banned.iter().find(|entry| entry.ban() == ban) else { continue };
            let name = entry.name.clone();
            // 期限上次停止時就寫進檔案的，遊戲自己會放。清單裡還有同名的人時，指令可能放錯人，所以不送。
            let twins = self.lists.banned.iter().filter(|other| other.name.eq_ignore_ascii_case(&name)).count() > 1;
            if twins && entry.expires.is_some_and(|at| at <= now) {
                self.timers.remove(&ban);
                continue;
            }
            // 沒有收到確認時，等一下再試。
            self.lifting.insert(ban, now + 30);
            self.act(Act::Pardon { name }, None, false);
        }
    }

    /// 到期了，伺服器卻說沒有封鎖：遊戲自己放了，或那個名稱現在是另一個人。
    /// 後者留著，停止時照 UUID 從檔案拿掉；每次問主控台都會多一行，所以隔久一點再試。
    fn already_lifted(&mut self, name: &str) {
        let now = now();
        for entry in self.lists.banned.iter().filter(|entry| entry.name == name) {
            let ban = entry.ban();
            if entry.expires.is_some_and(|at| at <= now) {
                self.timers.remove(&ban);
            } else if let Some(next) = self.lifting.get_mut(&ban) {
                *next = now + 3_600;
            }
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
            if let Act::Ban { name, until, .. } = &act {
                // 重讀清單時才知道是哪一筆，先記名稱。期限不在遊戲的檔案裡，所以要自己通知視窗。
                self.timers.retain(|who, _| !who.eq_ignore_ascii_case(name));
                self.timers.extend(until.map(|until| (name.clone(), until)));
                self.touched = None;
            }
            if lifted {
                self.already_lifted(act.who());
            }
            self.keep_timers();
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
        let broken = self.broken;
        (self.broken, self.unsaved, self.probed) = (false, None, None);
        if self.state == State::Stopping
            && !self.asked
            && (broken || self.closing.is_some_and(|since| since.elapsed() >= DOUBT))
        {
            // 還在處理指令，所以剛才說要關閉、或說當掉的是假的。
            (self.closing, self.stuck, self.reason) = (None, false, "");
            self.become_(if self.ready.is_some() { State::Running } else { State::Starting });
        }
        if !names.is_empty() {
            self.somebody_came();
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
