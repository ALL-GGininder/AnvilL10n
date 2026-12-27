//! 備份：排程、壓縮、放上雲端，以及關機前先存檔。

use super::*;

impl Keeper {
    /// 上次停止之後錯過了自動備份的世界，要在啟動之前補做。做不成也照樣啟動，並記下原因。
    /// 有改變之後才切換走的世界不會再等到下一次排定的時間，也在這時補做。
    /// 伺服器換過版本、這個世界還是舊版的，一啟動就回不去，所以不管自動備份開了沒有都要做。
    pub(super) fn missed(&self) -> VecDeque<String> {
        let (folder, config) = (&self.folder, &self.config);
        let mut worlds = VecDeque::new();
        if config.backup.every != Every::Off {
            worlds.extend(backup::left_behind(folder, config));
        }
        let now = world(folder, config);
        if (due(folder, config, self.failed_at) || worlds::will_upgrade(folder, config, &now))
            && folder.files(config).join(&now).join("level.dat").exists()
        {
            worlds.push_back(now);
        }
        worlds
    }

    /// 補做下一個世界；都做完了傳回 `false`。
    pub(super) fn make_up(&mut self) -> bool {
        let Some(world) = self.missed.pop_front() else { return false };
        let other = world != self::world(&self.folder, &self.config);
        self.saving = Some(Saving { other, ..Saving::new(false) });
        self.pack(world);
        true
    }

    /// 備份壓縮到一半就取消，等它收好自己的檔案；途中照樣收訊息。傳回 `true` 是沒有在壓縮了。
    pub(super) fn stop_packing(&mut self) -> bool {
        let Some(saving) = self.saving.as_mut().filter(|saving| saving.packing) else { return true };
        saving.interrupted = true;
        saving.cancel.now();
        false
    }

    pub(super) fn cancel_sending(&mut self) {
        self.send_again = false;
        if let Some(cancel) = &self.sending {
            cancel.now();
            self.cancelled.get_or_insert_with(Instant::now);
        }
    }

    /// 可以離開了。核對雲端的檔案時不會看有沒有取消，所以取消之後最多等 2 秒；沒放好的下次再放。
    pub(super) fn settled(&self) -> bool {
        self.sending.is_none() || self.cancelled.is_some_and(|at| at.elapsed() > Duration::from_secs(2))
    }

    /// 上次關閉很慢的伺服器，關機時可能存不完，所以有人在玩時更常存檔，少掉的才不會太多。
    /// 每次存檔，遊戲裡的 OP 都會看到一行訊息，所以平常不做。
    pub(super) fn save_often(&mut self) {
        let playing = !self.players.is_empty();
        self.played |= playing;
        let wanted = self.slow && self.played && !self.held && self.saving.is_none();
        if !wanted || self.saved_at.elapsed() < often() || !self.phrases.has("commands.save.success") || self.queued(&Goal::Save) {
            return;
        }
        // 最後一個人離開之後再存一次就好。
        (self.saved_at, self.played) = (Instant::now(), playing);
        self.orders.push_back(Order {
            command: "save-all".into(),
            good: &["commands.save.success"],
            bad: &["commands.save.failed"],
            limit: REPLY,
            goal: Goal::Save,
        });
    }

    /// 記下有人進來過，之後才會自動備份。寫不進去時由 [`Self::tick`] 再試。
    pub(super) fn remember_change(&mut self) {
        self.unwritten = backup::change(&self.folder, |book| book.dirty = true).is_err();
    }

    /// 自動備份沒有做成：等下一次排定的時間。
    pub(super) fn postpone(&mut self) {
        self.failed_at = now();
        let _ = backup::change(&self.folder, |book| book.last = now());
    }

    /// 執行中備份：停下自動存檔 → 全部寫進磁碟 → 壓縮 → 恢復自動存檔。
    pub(super) fn back_up(&mut self, manual: bool) -> Result<(), String> {
        if self.state != State::Running {
            return Err("伺服器執行中才能這樣備份。".into());
        }
        if self.saving.is_some() {
            return Err("正在備份，請等它完成。".into());
        }
        // 沒有語言檔就認不出回覆，不能確定自動存檔有沒有恢復。
        if !self.phrases.has("commands.save.success") {
            return Err("讀不到遊戲的語言檔，不能在執行中備份。請先停止伺服器再備份。".into());
        }
        self.saving = Some(Saving::new(manual));
        // 線上的名單可能被假的訊息改過，先核對：有人在線上時，備份之後世界還會改變。
        self.counted = false;
        self.look_at_players();
        self.orders.push_back(Order {
            command: "save-off".into(),
            good: &["commands.save.disabled", "commands.save.alreadyOff"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOff,
        });
        self.announce();
        Ok(())
    }

    pub(super) fn order_save_on(&mut self) {
        let order = Order {
            command: "save-on".into(),
            good: &["commands.save.enabled", "commands.save.alreadyOn"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOn,
        };
        // 要關閉時，排在其他的指令前面。
        if self.stop_after { self.orders.push_front(order) } else { self.orders.push_back(order) }
    }

    /// 在另一個執行緒壓縮，主控台照常收。
    pub(super) fn pack(&mut self, world: String) {
        let Some(saving) = &mut self.saving else { return };
        let (folder, config, tell) = (self.folder.clone(), self.config.clone(), self.tell.clone());
        let (manual, cancel, percent) = (saving.manual, saving.cancel.clone(), saving.percent.clone());
        // 還在線上的人會繼續改變世界；沒有人時，下一位進來才算。
        self.dirty = self.java.is_some() && (!self.players.is_empty() || !self.counted);
        saving.packing = true;
        thread::spawn(move || {
            let progress = |done: u64, total: u64| percent.store((done * 100 / total.max(1)) as u8, Relaxed);
            let result = backup::save(&folder, &config, &world, manual, false, &backup::fallback(), &cancel, &progress);
            let _ = tell.send(Event::Packed(result));
        });
    }

    /// 自動存檔恢復之後：記下結果，再放上雲端、刪掉舊的。
    pub(super) fn saved(&mut self) {
        let Some(saving) = self.saving.take() else { return };
        match saving.result {
            Some(Ok(file)) => {
                note(&self.folder, What::BackedUp, &file);
                self.settle();
            }
            Some(Err(reason)) => {
                // 自動備份失敗時，等下一次排定的時間，不要一直重試。因為停止或當掉才沒做成的，下次啟動再補做。
                if !saving.manual && !saving.other && !saving.interrupted && !self.stop_after {
                    self.postpone();
                }
                note(&self.folder, What::BackupFailed, &reason);
            }
            None => {}
        }
        if std::mem::take(&mut self.stop_after) && self.java.is_some() {
            let _ = self.say("stop");
            self.asked = true;
            // 現在才開始關閉，重新計時。
            (self.closing, self.stuck) = (Some(Instant::now()), false);
        }
        self.announce();
    }

    pub(super) fn settle(&mut self) {
        if self.hurry {
            return;
        }
        if self.sending.is_some() {
            self.send_again = true;
            return;
        }
        let (folder, plan, tell) = (self.folder.clone(), self.config.backup.clone(), self.tell.clone());
        let cancel = Cancel::default();
        let mine = cancel.clone();
        thread::spawn(move || {
            let (left, reason) = backup::send(&folder, &plan, &mine);
            let _ = backup::prune(&folder, &plan);
            let _ = tell.send(Event::Settled(left, reason));
        });
        self.sending = Some(cancel);
        self.announce();
    }
}

/// 該自動備份了，而且上次備份之後有人進來過。`failed_at` 是上次失敗的時間，可能寫不進紀錄。
pub(super) fn due(folder: &Folder, config: &Config, failed_at: u64) -> bool {
    let book = backup::book(folder);
    let now = now();
    // 時鐘往回調過：從現在重新算，否則要等很久才會再備份。
    if book.last > now {
        let _ = backup::change(folder, |book| book.last = now);
        return false;
    }
    let failed_at = if failed_at > now { 0 } else { failed_at };
    book.dirty && schedule::due(&config.backup, book.last.max(failed_at), now)
}

/// 有備份還沒放進同步資料夾。
pub(super) fn waits_for_cloud(folder: &Folder, config: &Config) -> bool {
    config.backup.to == Where::CloudFolder
        && backup::book(folder).saved.iter().any(|saved| saved.cloud.is_none() && saved.google.is_none() && !saved.stay)
}
