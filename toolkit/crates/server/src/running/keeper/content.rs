//! 資料包、難度，以及物品產生器送來的指令。

use super::hearing::is_plain;
use super::*;

impl Keeper {
    /// Paper：把設定裡改過的難度送給這個世界的三個維度。
    pub(super) fn set_difficulty(&mut self) {
        let Some((world, difficulty)) = players::pending_difficulty(&self.folder) else { return };
        let plain = !difficulty.is_empty() && difficulty.bytes().all(|b| b.is_ascii_alphanumeric());
        // 切換到別的世界時先留著，等切換回來。
        if world != self::world(&self.folder, &self.config) || !plain {
            return;
        }
        for dimension in ["overworld", "the_nether", "the_end"] {
            self.orders.push_back(Order {
                command: format!("execute in minecraft:{dimension} run difficulty {difficulty}"),
                good: &["commands.difficulty.success", "commands.difficulty.failure"],
                bad: &[],
                limit: REPLY,
                goal: Goal::Difficulty { last: dimension == "the_end" },
            });
        }
    }

    pub(super) fn look_at_packs(&mut self, asked: Option<(u64, u64)>) {
        self.orders.push_back(Order {
            command: "datapack list enabled".into(),
            good: packs::LISTED,
            bad: &[],
            limit: REPLY,
            goal: Goal::Packs(asked),
        });
    }

    pub(super) fn change_pack(&mut self, act: packs::Act, asked: Option<(u64, u64)>, waited: bool) {
        if matches!(act, packs::Act::Enable { .. }) {
            // 剛放進資料夾的，伺服器要先重新看一次才認得；列出清單時它會重看。
            self.look_at_packs(None);
        }
        let mut rest = act.commands();
        let command = rest.remove(0);
        let goal = Goal::Pack { act, rest, asked, waited, undoing: None };
        self.orders.push_back(Order { command, good: packs::GOOD, bad: packs::BAD, limit: RELOAD, goal });
    }

    /// 資料包的指令有結果了。
    pub(super) fn packed(
        &mut self, act: packs::Act, mut rest: Vec<String>, asked: Option<(u64, u64)>, waited: bool,
        undoing: Option<&'static str>, reply: &Reply,
    ) {
        let next = |command: String, rest: Vec<String>, undoing| Order {
            command,
            good: packs::GOOD,
            bad: packs::BAD,
            limit: RELOAD,
            goal: Goal::Pack { act: act.clone(), rest, asked, waited, undoing },
        };
        let problem = match (undoing, reply) {
            (Some(reason), _) => reason,
            (None, Reply::Good) if !rest.is_empty() => {
                let command = rest.remove(0);
                self.orders.push_front(next(command, rest, None));
                return;
            }
            // 遊戲先說「啟用」才重新載入，載入失敗就不會換。所以等它載入完，從清單看才知道。
            (None, Reply::Good) => {
                let goal = Goal::Packed { act, asked, waited };
                self.orders.push_front(Order { command: "datapack list enabled".into(), good: packs::LISTED, bad: &[], limit: RELOAD, goal });
                return;
            }
            // 停止時放進去的，伺服器啟動時會自己啟用：等著要做的已經達成了。
            (None, Reply::Bad("commands.datapack.enable.failed" | "commands.datapack.disable.failed")) if waited => "",
            (None, Reply::Bad(key)) => explain_pack(key),
            (None, Reply::Silence) => "沒有收到伺服器的確認，請看清單有沒有改變。",
        };
        // 調整順序時已經停用、卻排不進去：照原來的方式再啟用。
        if undoing.is_none() && !problem.is_empty() && matches!(act, packs::Act::Move { .. }) && rest.is_empty() {
            let command = packs::Act::Enable { name: act.name().into() }.commands().remove(0);
            self.orders.push_front(next(command, vec![], Some(problem)));
            return;
        }
        self.pack_done(act, asked, waited, problem);
    }

    pub(super) fn pack_done(&mut self, act: packs::Act, asked: Option<(u64, u64)>, waited: bool, problem: &str) {
        if waited {
            let _ = players::change_pending_packs(&self.folder, |all| all.retain(|other| *other != act));
            if !problem.is_empty() {
                note(&self.folder, What::ActFailed, &format!("資料包 {}：{problem}", act.name()));
            }
        }
        self.reply_to(asked, (!problem.is_empty()).then_some(problem));
        // 不管成不成功，都把伺服器真正的狀態告訴視窗。
        self.look_at_packs(None);
    }

    pub(super) fn deliver(&mut self, command: &str, version: &str, to: Option<&str>, asked: (u64, u64)) -> Result<(), String> {
        if self.state != State::Running {
            return Err("伺服器還沒啟動完成，或正在關閉。".into());
        }
        if version != self.config.version {
            return Err(format!("指令是 {version} 的，伺服器是 {}。請先把產生器換成同一個版本，檢查過再送。", self.config.version));
        }
        match to {
            Some(name) if !self.players.iter().any(|other| other == name) => return Err("這位玩家現在不在線上。".into()),
            Some(name) if !is_plain(name) => return Err("這位玩家的名稱不能用在指令裡。".into()),
            None if self.players.is_empty() => return Err("現在沒有人在線上。".into()),
            _ => {}
        }
        let ready = deliver::prepare(command, to)?;
        let who = to.unwrap_or_default().to_owned();
        self.orders.push_back(Order { command: ready.command, good: ready.good, bad: ready.bad, limit: REPLY, goal: Goal::Deliver { who, asked } });
        Ok(())
    }
}

fn explain_pack(key: &str) -> &'static str {
    match key {
        "commands.datapack.enable.failed" => "已經啟用了。",
        "commands.datapack.disable.failed" => "本來就沒有啟用。",
        "commands.datapack.unknown" => "伺服器找不到這個資料包，內容可能有錯。",
        "commands.datapack.enable.failed.no_flags" => "這個資料包需要世界在建立時就打開的實驗功能。",
        "commands.datapack.disable.failed.feature" => "世界需要這個資料包，不能停用。",
        _ => "伺服器說沒有做到，原因請看主控台。",
    }
}
