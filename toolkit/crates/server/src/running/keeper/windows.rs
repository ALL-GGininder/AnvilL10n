//! 和視窗往來：連線、狀態、主控台的內容與要求。

use super::*;

impl Keeper {
    /// 回答之前收到的要求。
    pub(super) fn reply_to(&mut self, asked: Option<(u64, u64)>, problem: Option<&str>) {
        if let Some((window, id)) = asked
            && let Some(window) = self.windows.get_mut(&window)
        {
            window.send(encode(&Tell::Answer { id, error: problem.map(str::to_owned) }));
        }
    }

    fn status(&self) -> Tell {
        Tell::State(Status {
            state: self.state,
            since: self.since,
            stuck: self.stuck,
            players: self.players.clone(),
            saving: self.saving.as_ref().map(|saving| saving.percent.load(Relaxed)),
            autosave_off: self.autosave_off,
            held: self.held,
            not_in_cloud: self.not_in_cloud,
            sending: self.sending.is_some(),
            lists: self.revision,
            deaths: self.death_count,
            again: self.again.map_or(0, |at| now() + at.saturating_duration_since(Instant::now()).as_secs()),
            starting: self.early,
        })
    }

    pub(super) fn announce(&mut self) {
        // 有人進來或離開也會走到這裡。
        self.stay_awake();
        let text = encode(&self.status());
        self.broadcast(&text, true);
    }

    /// 送出還沒送過的行。
    pub(super) fn broadcast_lines(&mut self) {
        let sent = std::mem::replace(&mut self.sent, self.number);
        if sent == self.number {
            return;
        }
        let lines: Vec<Shown> = self.lines.iter().filter(|line| line.number > sent).cloned().collect();
        for lines in pages(lines) {
            self.broadcast(&encode(&Tell::Lines { lines }), false);
        }
    }

    pub(super) fn broadcast(&mut self, text: &str, limited: bool) {
        for window in self.windows.values_mut().filter(|window| window.greeted && (limited || !window.limited)) {
            window.send(text.into());
        }
    }

    pub(super) fn visit(&mut self, event: Event) {
        match event {
            Event::Joined(number, stream) => {
                let (out, queue) = sync_channel::<String>(QUEUE);
                let writer = stream.clone();
                thread::spawn(move || {
                    for text in queue {
                        if (&writer).write_all(text.as_bytes()).is_err() {
                            break;
                        }
                    }
                });
                self.windows.insert(number, Window { stream, out, greeted: false, limited: false, deaf: false });
            }
            Event::Left(number) => _ = self.windows.remove(&number),
            // 沒有視窗可以說明，所以做不到就算了：伺服器正在結束。
            Event::Chosen(Choice::Stop) => _ = self.stop(),
            Event::Chosen(Choice::Leaving) => {
                self.hurry = true;
                if !self.asked && !self.over {
                    self.reason = "Windows 要登出或關機";
                }
                let _ = self.stop();
                // 存不完的話，這個程序也會被結束，來不及再記。
                if self.java.is_some() {
                    self.took(SLOW);
                }
            }
            Event::Packed(number, result) => {
                // 壓縮途中有人進來：備份做好時清掉的記號要放回來，否則之後不會再自動備份。
                if self.dirty {
                    self.remember_change();
                }
                let Some(saving) = self.saving.as_mut().filter(|saving| saving.packing && saving.number == number) else {
                    // 不等了之後才做好的：取消時已經全部讀完，所以檔案是好的，也已經在清單裡。
                    if let Ok(saved) = result {
                        note(&self.folder, What::BackedUp, &saved.told());
                        self.settle();
                    }
                    return;
                };
                saving.packing = false;
                if saving.disturbed && result.as_ref().is_err_and(backup::is_cancelled) {
                    return self.save_again();
                }
                saving.busy = result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::ResourceBusy);
                saving.result = Some(match result {
                    Ok(saved) => Ok(saved.told()),
                    Err(e) if backup::is_cancelled(&e) && saving.interrupted => Err(INTERRUPTED.into()),
                    Err(e) if backup::is_cancelled(&e) => Err("取消了".into()),
                    Err(e) if e.kind() == io::ErrorKind::StorageFull => Err("放備份的磁碟空間不夠".into()),
                    Err(e) => Err(e.to_string()),
                });
                // 要停止時，`save-on` 已經和 `stop` 一起送出了。
                if self.catching_up || self.asked { self.saved() } else { self.wrap_up() }
            }
            Event::Settled(left, reason) => {
                self.sending = None;
                self.not_in_cloud = left;
                if let Some(reason) = reason.filter(|_| self.cancelled.is_none()) {
                    note(&self.folder, What::CloudFailed, &reason);
                }
                if std::mem::take(&mut self.send_again) {
                    self.settle();
                }
                self.announce();
            }
            Event::Chosen(Choice::Open) => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = detach(&exe, &[]);
                }
            }
            Event::Said(number, text) => {
                let answers = serde_json::from_str::<Ask>(&text).ok().and_then(|ask| self.answer(number, ask));
                match (answers, self.windows.get_mut(&number)) {
                    (Some(answers), Some(window)) => answers.iter().for_each(|answer| window.send(encode(answer))),
                    // 不照規矩的連線直接關掉，後面說的都不算。
                    (None, Some(window)) => {
                        window.stream.close();
                        self.windows.remove(&number);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// `None` 是不照規矩，要關掉這條連線。
    fn answer(&mut self, number: u64, ask: Ask) -> Option<Vec<Tell>> {
        let window = self.windows.get_mut(&number)?;
        if let Ask::Hello { protocol, run, after, .. } = ask {
            if std::mem::replace(&mut window.greeted, true) {
                return None;
            }
            window.limited = protocol != PROTOCOL;
            let limited = window.limited;
            let mine = self.run;
            let app = env!("CARGO_PKG_VERSION").into();
            let mut answers = vec![Tell::Hello { protocol: PROTOCOL, app, run: mine }, self.status()];
            if !limited {
                // 最大的數字是「不要主控台」，只看一眼狀態時用。
                let after = if run == mine || after == u64::MAX { after } else { 0 };
                let lines: Vec<Shown> = self.lines.iter().filter(|line| line.number > after).cloned().collect();
                answers.extend(pages(lines).into_iter().map(|lines| Tell::Lines { lines }));
            }
            return Some(answers);
        }
        if !window.greeted {
            return None;
        }
        let limited = window.limited;
        let (id, result) = match ask {
            Ask::State { id } => return Some(vec![self.status(), Tell::Answer { id, error: None }]),
            Ask::Stop { id } => (id, self.stop()),
            Ask::Command { id, .. } | Ask::Kill { id, .. } | Ask::Backup { id } | Ask::CancelBackup { id } | Ask::Player { id, .. } | Ask::Restart { id }
            | Ask::Packs { id } | Ask::Pack { id, .. } | Ask::Deliver { id, .. }
                if limited =>
            {
                (id, Err("這個伺服器是另一個版本的 AnvilKit 開啟的，只能看狀態和停止。".into()))
            }
            Ask::Command { id, text } => (id, self.command(&text)),
            Ask::Kill { id, sure } => (id, self.kill(sure)),
            Ask::Backup { id } => (id, self.back_up(true)),
            Ask::Packs { id } | Ask::Pack { id, .. } if self.state != State::Running => (id, Err("伺服器還沒啟動完成，或正在關閉。".into())),
            Ask::Packs { id } => {
                self.look_at_packs(Some((number, id)));
                return Some(vec![]);
            }
            Ask::Pack { id, act } => match act.check() {
                Ok(()) => {
                    self.change_pack(act, Some((number, id)), false);
                    return Some(vec![]);
                }
                Err(reason) => (id, Err(reason)),
            },
            Ask::Deliver { id, command, version, to } => match self.deliver(&command, &version, to.as_deref(), (number, id)) {
                Ok(()) => return Some(vec![]),
                Err(reason) => (id, Err(reason)),
            },
            Ask::Restart { id } => match &mut self.again {
                Some(at) => {
                    *at = Instant::now();
                    (id, Ok(()))
                }
                None => (id, Err("伺服器沒有在等著重開。".into())),
            },
            Ask::Player { id, act } => match self.can_act(&act) {
                Ok(()) => {
                    // 伺服器回覆之後才回答，見 `acted`。
                    self.act(act, Some((number, id)), false);
                    return Some(vec![]);
                }
                Err(reason) => (id, Err(reason)),
            },
            Ask::CancelBackup { id } => {
                if let Some(saving) = &mut self.saving {
                    saving.drop_it();
                }
                (id, Ok(()))
            }
            Ask::Hello { .. } => return None,
        };
        Some(vec![Tell::Answer { id, error: result.err() }])
    }
}

impl Window {
    fn send(&mut self, text: String) {
        if self.deaf {
            return;
        }
        match self.out.try_send(text) {
            Ok(()) => {}
            // 視窗沒有在收：斷線，讓它重新連上來接著收。
            Err(TrySendError::Full(_)) => {
                self.deaf = true;
                self.stream.close();
            }
            // 視窗已經離開。它送出的還沒讀完，所以不關。
            Err(TrySendError::Disconnected(_)) => self.deaf = true,
        }
    }
}

/// 一則訊息有長度上限，所以分批。控制字元跳脫之後是 6 個字，不能只看行數。
fn pages(lines: Vec<Shown>) -> Vec<Vec<Shown>> {
    let width = |c: char| {
        if c.is_control() {
            6
        } else if matches!(c, '"' | '\\') {
            2
        } else {
            c.len_utf8()
        }
    };
    let (mut all, mut bytes) = (vec![], 0);
    for line in lines {
        let more: usize = line.text.chars().map(width).sum();
        match all.last_mut() {
            Some(page) if Vec::len(page) < PAGE && bytes + more <= PAGE_BYTES => page.push(line),
            _ => {
                all.push(vec![line]);
                bytes = 0;
            }
        }
        bytes += more;
    }
    all
}

pub(super) fn hear(number: u64, stream: &Stream, tell: &SyncSender<Event>) {
    let mut input = BufReader::new(stream);
    while let Ok(Some(line)) = read_line(&mut input) {
        if tell.send(Event::Said(number, line)).is_err() {
            return;
        }
    }
    stream.close();
    let _ = tell.send(Event::Left(number));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_stay_below_the_limit() {
        let line = |text: String| Shown { number: 1, level: None, text };
        let wide = pages((0..200).map(|_| line("\u{1}".repeat(WIDTH))).collect());
        assert_eq!(wide.iter().map(Vec::len).sum::<usize>(), 200);
        for lines in wide {
            assert!(encode(&Tell::Lines { lines }).len() < PAGE_BYTES + (16 << 10));
        }
        assert_eq!(
            pages((0..130).map(|_| line("a".into())).collect()).iter().map(Vec::len).collect::<Vec<_>>(),
            [64, 64, 2]
        );
        assert!(pages(vec![]).is_empty());
    }
}
