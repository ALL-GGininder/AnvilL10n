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
        let now = &self.world;
        if (due(folder, config, self.failed_at) || worlds::will_upgrade(folder, config, now))
            && crate::level::there(&folder.files(config).join(now))
        {
            worlds.push_back(now.clone());
        }
        worlds
    }

    /// 補做下一個世界；都做完了傳回 `false`。
    pub(super) fn make_up(&mut self) -> bool {
        let Some(world) = self.missed.pop_front() else { return false };
        let other = world != self.world;
        self.saving = Some(Saving { other, ..Saving::new(false) });
        self.pack(world);
        true
    }

    /// 備份壓縮到一半就取消，等它收好自己的檔案；途中照樣收訊息。傳回 `true` 是沒有在壓縮了。
    pub(super) fn stop_packing(&mut self) -> bool {
        let Some(saving) = self.saving.as_mut().filter(|saving| saving.packing) else { return true };
        saving.interrupt();
        false
    }

    /// 取消了，磁碟卻沒有回應：不等了。留下的 `.part` 下次啟動時會清掉。
    pub(super) fn give_up_packing(&mut self) {
        let Some(saving) = self.saving.as_ref().filter(|saving| saving.packing) else { return };
        if saving.cancelled.is_some_and(|at| at.elapsed() > WIND_UP) {
            self.visit(Event::Packed(saving.number, Err(io::ErrorKind::ConnectionAborted.into())));
        }
    }

    pub(super) fn cancel_sending(&mut self) {
        self.send_again = false;
        if let Some(cancel) = &self.sending {
            cancel.now();
            self.cancelled.get_or_insert_with(Instant::now);
        }
    }

    /// 可以離開了。核對雲端的檔案時不會看有沒有取消，所以取消之後不會一直等；沒放好的下次再放。
    pub(super) fn settled(&self) -> bool {
        self.sending.is_none() || self.cancelled.is_some_and(|at| at.elapsed() > WIND_UP)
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

    /// 這次執行有人進來過。
    pub(super) fn somebody_came(&mut self) {
        if !std::mem::replace(&mut self.dirty, true) {
            self.remember_change();
        }
    }

    /// 記下有人進來過，之後才會自動備份。寫不進去時由 [`Self::tick`] 再試。
    pub(super) fn remember_change(&mut self) {
        self.unwritten = backup::change(&self.folder, |book| book.touch(&self.world)).is_err();
    }

    /// 自動備份沒有做成：等下一次排定的時間。
    pub(super) fn postpone(&mut self) {
        self.failed_at = now();
        let _ = backup::change(&self.folder, |book| book.last = now());
    }

    /// 使用者或別的工具停下、打開了自動存檔。
    pub(super) fn hold(&mut self, held: bool) {
        if std::mem::replace(&mut self.held, held) != held {
            self.announce();
        }
    }

    /// 備份途中，外掛或 OP 打開了自動存檔：這一份可能前後不一致。收好之後重新來過，見 [`Self::save_again`]。
    pub(super) fn disturbed(&mut self) {
        let Some(saving) = &mut self.saving else { return };
        if saving.off && saving.result.is_none() && !saving.cancel.is() {
            if saving.packing {
                saving.drop_it();
            }
            saving.disturbed = true;
        }
    }

    pub(super) fn save_again(&mut self) {
        let Some(saving) = &mut self.saving else { return };
        saving.takes += 1;
        if saving.takes == TAKES {
            saving.result = Some(Err("備份途中自動存檔一直被打開（save-on），做出來的不完整，所以沒有留下".into()));
            return self.wrap_up();
        }
        (saving.off, saving.disturbed, saving.cancel, saving.cancelled) = (false, false, Cancel::default(), None);
        saving.percent.store(0, Relaxed);
        self.order_save_off();
    }

    /// 壓縮好了，或不做了：恢復自動存檔，收到確認才算做完。本來就停著的不動它。
    pub(super) fn wrap_up(&mut self) {
        if self.saving.as_ref().is_some_and(|saving| saving.keep_off) { self.saved() } else { self.order_save_on() }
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
        self.saving = Some(Saving { keep_off: self.held, ..Saving::new(manual) });
        // 線上的名單可能被假的訊息改過，先核對：有人在線上時，備份之後世界還會改變。
        self.counted = false;
        self.look_at_players();
        self.order_save_off();
        self.announce();
        Ok(())
    }

    fn order_save_off(&mut self) {
        self.orders.push_back(Order {
            command: "save-off".into(),
            good: &["commands.save.disabled", "commands.save.alreadyOff"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOff,
        });
    }

    pub(super) fn order_save_on(&mut self) {
        self.orders.push_back(Order {
            command: "save-on".into(),
            good: &["commands.save.enabled", "commands.save.alreadyOn"],
            bad: &[],
            limit: REPLY,
            goal: Goal::SaveOn,
        });
    }

    /// 在另一個執行緒壓縮，主控台照常收。
    pub(super) fn pack(&mut self, world: String) {
        let Some(saving) = &mut self.saving else { return };
        self.packs += 1;
        saving.number = self.packs;
        let number = saving.number;
        let (folder, config, tell) = (self.folder.clone(), self.config.clone(), self.tell.clone());
        let (manual, cancel, percent) = (saving.manual, saving.cancel.clone(), saving.percent.clone());
        // 還在線上的人會繼續改變世界；沒有人時，下一位進來才算。
        self.dirty = self.java.is_some() && (!self.players.is_empty() || !self.counted);
        saving.packing = true;
        thread::spawn(move || {
            let progress = |done: u64, total: u64| percent.store((done * 100 / total.max(1)) as u8, Relaxed);
            let result = backup::save(&folder, &config, &world, manual, false, &backup::fallback(), &cancel, &progress);
            let _ = tell.send(Event::Packed(number, result));
        });
    }

    /// 自動存檔恢復之後：記下結果，再放上雲端、刪掉舊的。
    pub(super) fn saved(&mut self) {
        let Some(saving) = self.saving.take() else { return };
        match saving.result {
            Some(Ok(file)) => {
                (self.soon, self.busy) = (None, 0);
                note(&self.folder, What::BackedUp, &file);
                self.settle();
            }
            Some(Err(reason)) => {
                // 自動備份失敗時，等下一次排定的時間，不要一直重試。因為停止或當掉才沒做成的，下次啟動再補做。
                if !saving.manual && !saving.other && !saving.interrupted {
                    self.postpone();
                    // 只是有檔案被占著的話，過幾分鐘再試，不要等到隔天。試了三次還不行才等下一次。
                    let again = saving.busy && self.busy < 3;
                    self.busy = if again { self.busy + 1 } else { 0 };
                    self.soon = again.then(|| Instant::now() + often() * 5);
                }
                note(&self.folder, What::BackupFailed, &reason);
            }
            None => {}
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
