//! 讀寫指令裡的 SNBT。
//!
//! 1.21.5 換了一套語法，讀寫都要分開處理：
//!
//! | | 1.21.4 以前 | 1.21.5 起 |
//! |---|---|---|
//! | 字串跳脫 | 只有 `\\` 和引號 | 另有 `\n`、`\t`、`\xHH`、`\uHHHH` 等 |
//! | 清單 | 所有值要是同一種型別 | 可以混用 |
//! | 不加引號的文字 | 可以用數字開頭 | 不可以；像數字卻不合法的內容會被拒絕 |
//! | `[I;…]` 的元素 | 型別要完全相同 | 沒寫型別時照陣列的型別；不能用 `true` |
//!
//! 依據：1.20.6、1.21.4 的 `TagParser` 與 26.4.1 的 `SnbtGrammar`（讀碼）。

/// 巢狀的上限。遊戲是 512；這裡訂低一點，讀取時才不會用完 1 MB 的堆疊（Windows 主執行緒的預設大小）。
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Bool(bool),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(String),
    List(Vec<Node>),
    Compound(Vec<(Key, Node)>),
    /// `[B;…]`、`[I;…]`、`[L;…]`。
    Array(char, Vec<i64>),
}

/// 一個值和它在原文的位置（位元組）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub value: Value,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Key {
    pub text: String,
    pub start: usize,
}

/// 語法錯誤。`at` 是原文的位元組位置。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnbtError {
    pub at: usize,
    pub message: String,
}

impl Node {
    pub fn str(&self) -> Option<&str> {
        match &self.value {
            Value::Str(text) => Some(text),
            _ => None,
        }
    }

    /// 遊戲讀數字欄位時接受任何數字型別。
    pub fn number(&self) -> Option<f64> {
        Some(match self.value {
            Value::Bool(v) => f64::from(u8::from(v)),
            Value::Byte(v) => v.into(),
            Value::Short(v) => v.into(),
            Value::Int(v) => v.into(),
            Value::Long(v) => v as f64,
            Value::Float(v) => v.into(),
            Value::Double(v) => v,
            _ => return None,
        })
    }

    pub fn int(&self) -> Option<i64> {
        match self.value {
            Value::Long(v) => Some(v),
            // 遊戲把小數轉成 32 位元整數，太大時停在上限：`2147483647f` 就是 2147483647。
            Value::Float(_) | Value::Double(_) => self.number().map(|v| i64::from(v as i32)),
            _ => self.number().map(|v| v as i64),
        }
    }

    pub fn bool(&self) -> Option<bool> {
        self.number().map(|v| v != 0.0)
    }

    pub fn list(&self) -> Option<&[Node]> {
        match &self.value {
            Value::List(list) => Some(list),
            _ => None,
        }
    }

    /// 清單或陣列的元素。遊戲把 `[I;1,2]` 當成一般的數字清單，1.21.4 讀回時也會這樣印。
    pub fn elements(&self) -> Option<Vec<Node>> {
        match &self.value {
            Value::Array(_, numbers) => {
                let node = |&number| Node { value: Value::Long(number), start: self.start, end: self.end };
                Some(numbers.iter().map(node).collect())
            }
            _ => self.list().map(<[Node]>::to_vec),
        }
    }

    pub fn entries(&self) -> Option<&[(Key, Node)]> {
        match &self.value {
            Value::Compound(entries) => Some(entries),
            _ => None,
        }
    }

    /// 重複的鍵以最後一個為準，和遊戲相同。
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.entries()?.iter().rev().find(|(k, _)| k.text == key).map(|(_, node)| node)
    }

    /// 同一種標籤的編號相同。
    fn tag(&self) -> u8 {
        match &self.value {
            Value::Bool(_) | Value::Byte(_) => 1,
            Value::Short(_) => 2,
            Value::Int(_) => 3,
            Value::Long(_) => 4,
            Value::Float(_) => 5,
            Value::Double(_) => 6,
            Value::Array('B', _) => 7,
            Value::Str(_) => 8,
            Value::List(_) => 9,
            Value::Compound(_) => 10,
            Value::Array('I', _) => 11,
            Value::Array(..) => 12,
        }
    }
}

/// 逐字讀取。物品參數和 SNBT 共用。
pub(crate) struct Reader<'a> {
    pub src: &'a str,
    pub at: usize,
    /// 1.21.5 起的語法。
    pub modern: bool,
    /// 最後一個元素後面可以多一個逗號。JSON 不行。
    trailing_comma: bool,
    depth: usize,
}

impl<'a> Reader<'a> {
    pub fn new(src: &'a str, modern: bool) -> Self {
        Self { src, at: 0, modern, trailing_comma: true, depth: 0 }
    }

    pub fn peek(&self) -> Option<char> {
        self.src[self.at..].chars().next()
    }

    pub fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    pub fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.at += c.len_utf8();
        }
        found
    }

    pub fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.next();
        }
    }

    pub fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let start = self.at;
        while self.peek().is_some_and(&accept) {
            self.next();
        }
        &self.src[start..self.at]
    }

    pub fn error<T>(&self, message: impl Into<String>) -> Result<T, SnbtError> {
        Err(SnbtError { at: self.at, message: message.into() })
    }

    pub fn expect(&mut self, c: char) -> Result<(), SnbtError> {
        if self.eat(c) {
            return Ok(());
        }
        match self.peek() {
            Some(found) => self.error(format!("這裡應該是「{c}」，卻是「{found}」。")),
            None => self.error(format!("內容不完整，少了「{c}」。")),
        }
    }

    pub fn value(&mut self) -> Result<Node, SnbtError> {
        self.skip_space();
        let start = self.at;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.error(format!("巢狀超過 {MAX_DEPTH} 層，工具不處理。"));
        }
        let value = match self.peek() {
            None => return self.error("內容不完整，這裡少了一個值。"),
            Some('{') => self.compound()?,
            Some('[') => self.list()?,
            Some('"' | '\'') => Value::Str(self.quoted()?),
            Some(_) => self.bare()?,
        };
        self.depth -= 1;
        Ok(Node { value, start, end: self.at })
    }

    fn compound(&mut self) -> Result<Value, SnbtError> {
        self.expect('{')?;
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            if (entries.is_empty() || self.trailing_comma) && self.eat('}') {
                return Ok(Value::Compound(entries));
            }
            let start = self.at;
            let text = match self.peek() {
                Some('"' | '\'') => self.quoted()?,
                _ => self.take_while(is_bare).to_owned(),
            };
            if text.is_empty() {
                return Err(SnbtError { at: start, message: "這裡應該是欄位名稱。".into() });
            }
            self.skip_space();
            self.expect(':')?;
            let node = self.value()?;
            entries.push((Key { text, start }, node));
            self.skip_space();
            if !self.eat(',') {
                self.expect('}')?;
                return Ok(Value::Compound(entries));
            }
        }
    }

    fn list(&mut self) -> Result<Value, SnbtError> {
        self.expect('[')?;
        if let Some(kind) = self.array_kind() {
            return self.array(kind);
        }
        let mut list: Vec<Node> = Vec::new();
        loop {
            self.skip_space();
            if (list.is_empty() || self.trailing_comma) && self.eat(']') {
                return Ok(Value::List(list));
            }
            let node = self.value()?;
            if !self.modern && list.first().is_some_and(|first| first.tag() != node.tag()) {
                let message = "1.21.4 以前，清單裡的值要是同一種型別。".into();
                return Err(SnbtError { at: node.start, message });
            }
            list.push(node);
            self.skip_space();
            if !self.eat(',') {
                self.expect(']')?;
                return Ok(Value::List(list));
            }
        }
    }

    /// 陣列開頭的 `I;`。1.21.5 起中間可以有空白。
    fn array_kind(&mut self) -> Option<char> {
        let start = self.at;
        if self.modern {
            self.skip_space();
        }
        let kind = self.next();
        if self.modern {
            self.skip_space();
        }
        match kind {
            Some(kind @ ('B' | 'I' | 'L')) if self.eat(';') => Some(kind),
            _ => {
                self.at = start;
                None
            }
        }
    }

    fn array(&mut self, kind: char) -> Result<Value, SnbtError> {
        let mut numbers = Vec::new();
        loop {
            self.skip_space();
            if self.eat(']') {
                return Ok(Value::Array(kind, numbers));
            }
            let start = self.at;
            let token = self.take_while(is_bare);
            let value = match token {
                "" => None,
                token if self.modern => modern_number(&with_type(token, kind)),
                token => Some(old_scalar(token)),
            };
            let fits = match value {
                Some(Value::Bool(_)) => !self.modern && kind == 'B',
                Some(Value::Byte(_)) => self.modern || kind == 'B',
                Some(Value::Short(_)) => self.modern && kind != 'B',
                Some(Value::Int(_)) => kind == 'I' || self.modern && kind == 'L',
                Some(Value::Long(_)) => kind == 'L',
                _ => false,
            };
            match value.map(|value| Node { value, start, end: self.at }).and_then(|node| node.int()) {
                Some(number) if fits => numbers.push(number),
                _ => {
                    let suffix = match kind {
                        'B' => "，例如 1b",
                        'L' => "，例如 1L",
                        _ => "",
                    };
                    let message = format!("[{kind};…] 裡只能放對應型別的整數{suffix}。");
                    return Err(SnbtError { at: start, message });
                }
            }
            self.skip_space();
            if !self.eat(',') {
                self.expect(']')?;
                return Ok(Value::Array(kind, numbers));
            }
        }
    }

    fn quoted(&mut self) -> Result<String, SnbtError> {
        let start = self.at;
        let quote = self.next().unwrap_or('"');
        let mut text = String::new();
        // `\uD83D\uDE00` 這種寫法是兩個 UTF-16 單位，要湊成一個字。
        let mut high: Option<u32> = None;
        loop {
            let at = self.at;
            let Some(c) = self.next() else {
                return Err(SnbtError { at: start, message: "這個字串沒有結尾的引號。".into() });
            };
            let code = if c == '\\' {
                self.escape(quote)?
            } else if c == quote {
                if high.is_some() {
                    return Err(SnbtError { at, message: "字元編碼不完整。".into() });
                }
                return Ok(text);
            } else {
                c.into()
            };
            let code = match (high.take(), code) {
                (None, 0xD800..=0xDBFF) => {
                    high = Some(code);
                    continue;
                }
                (Some(first), 0xDC00..=0xDFFF) => 0x10000 + ((first - 0xD800) << 10) + (code - 0xDC00),
                (Some(_), _) => return Err(SnbtError { at, message: "字元編碼不完整。".into() }),
                (None, _) => code,
            };
            match char::from_u32(code) {
                Some(c) => text.push(c),
                None => return Err(SnbtError { at, message: "沒有這個字元編碼。".into() }),
            }
        }
    }

    /// 反斜線後面的內容。
    fn escape(&mut self, quote: char) -> Result<u32, SnbtError> {
        let at = self.at - 1;
        let c = self.next();
        if let Some(c) = c
            && (c == '\\' || c == quote)
        {
            return Ok(c.into());
        }
        if !self.modern {
            let message = "1.21.4 以前，字串裡的反斜線後面只能接反斜線或同一種引號。".into();
            return Err(SnbtError { at, message });
        }
        let digits = match c {
            Some('b') => return Ok(0x08),
            Some('s') => return Ok(0x20),
            Some('t') => return Ok(0x09),
            Some('n') => return Ok(0x0A),
            Some('f') => return Ok(0x0C),
            Some('r') => return Ok(0x0D),
            Some(c @ ('"' | '\'')) => return Ok(c.into()),
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            Some('N') => {
                let message = "工具不支援 \\N{…} 寫法，請直接輸入那個字。".into();
                return Err(SnbtError { at, message });
            }
            _ => return Err(SnbtError { at, message: "沒有這種跳脫寫法。".into() }),
        };
        let code = self.src.get(self.at..self.at + digits).filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()));
        match code.and_then(|s| u32::from_str_radix(s, 16).ok()) {
            Some(code) => {
                self.at += digits;
                Ok(code)
            }
            None => Err(SnbtError { at, message: format!("這裡要有 {digits} 位十六進位數字。") }),
        }
    }

    /// 沒加引號的值：數字、`true`、`false` 或文字。
    fn bare(&mut self) -> Result<Value, SnbtError> {
        let start = self.at;
        let token = self.take_while(is_bare);
        if token.is_empty() {
            let c = self.peek().unwrap_or(' ');
            return self.error(format!("這裡應該是一個值，卻是「{c}」。"));
        }
        if !self.modern {
            return Ok(old_scalar(token));
        }
        if token.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.')) {
            return modern_number(token).ok_or_else(|| SnbtError {
                at: start,
                message: format!("「{token}」不是正確的數字。文字以數字開頭時要加引號。"),
            });
        }
        // 不分大小寫：`True` 也可以。
        if token.eq_ignore_ascii_case("true") || token.eq_ignore_ascii_case("false") {
            return Ok(Value::Bool(token.eq_ignore_ascii_case("true")));
        }
        self.skip_space();
        if self.peek() == Some('(') { self.operation(token, start) } else { Ok(Value::Str(token.into())) }
    }

    /// 1.21.5 起的 `bool(…)` 與 `uuid(…)`。
    fn operation(&mut self, name: &str, start: usize) -> Result<Value, SnbtError> {
        self.expect('(')?;
        let argument = self.value()?;
        self.skip_space();
        self.expect(')')?;
        let result = match name {
            "bool" => argument.bool().map(Value::Bool),
            "uuid" => argument
                .str()
                .and_then(parse_loose_uuid)
                .map(|uuid| Value::Array('I', uuid.iter().map(|&part| part.into()).collect())),
            _ => None,
        };
        result.ok_or_else(|| SnbtError { at: start, message: format!("「{name}(…)」的寫法不正確。") })
    }
}

/// 讀完整段文字；後面不能有多餘的內容。
pub(crate) fn parse(src: &str, modern: bool) -> Result<Node, SnbtError> {
    finish(Reader::new(src, modern))
}

/// 寬鬆的 JSON：鍵和文字可以不加引號或用單引號，但結尾不能多一個逗號。
pub(crate) fn parse_loose_json(src: &str) -> Result<Node, SnbtError> {
    finish(Reader { trailing_comma: false, ..Reader::new(src, true) })
}

fn finish(mut reader: Reader) -> Result<Node, SnbtError> {
    let node = reader.value()?;
    reader.skip_space();
    match reader.peek() {
        None => Ok(node),
        Some(c) => reader.error(format!("後面多了「{c}」。")),
    }
}

fn is_bare(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+')
}

/// `12.5e-3` 這種十進位小數，不含型別字尾。
fn is_decimal(text: &str, need_dot: bool) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (body, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    digits(whole)
        && digits(fraction)
        && whole.len() + fraction.len() > 0
        && exponent_ok
        && (!need_dot || body.contains('.'))
}

/// 沒有多餘前導零的十進位整數。
fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    digits == "0" || (!digits.is_empty() && !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// 1.21.4 以前：看起來像數字卻超出範圍時，遊戲會當成文字。
fn old_scalar(token: &str) -> Value {
    let (body, suffix) = token.split_at(token.len() - 1);
    let parsed = match suffix.to_ascii_lowercase().as_str() {
        "f" if is_decimal(body, false) => body.parse().ok().map(Value::Float),
        "d" if is_decimal(body, false) => body.parse().ok().map(Value::Double),
        "b" if is_integer(body) => body.parse().ok().map(Value::Byte),
        "s" if is_integer(body) => body.parse().ok().map(Value::Short),
        "l" if is_integer(body) => body.parse().ok().map(Value::Long),
        _ if is_integer(token) => token.parse().ok().map(Value::Int),
        _ if is_decimal(token, true) => token.parse().ok().map(Value::Double),
        _ if token.eq_ignore_ascii_case("true") => Some(Value::Bool(true)),
        _ if token.eq_ignore_ascii_case("false") => Some(Value::Bool(false)),
        _ => None,
    };
    parsed.unwrap_or_else(|| Value::Str(token.into()))
}

/// 1.21.5 起：另有底線分隔、`0x`、`0b`，以及 `u`／`s` 與型別字尾的組合。
fn modern_number(token: &str) -> Option<Value> {
    let hex = token.trim_start_matches(['+', '-']).get(..2).is_some_and(|start| start.eq_ignore_ascii_case("0x"));
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_digit(if hex { 16 } else { 10 }));
    // 底線只能夾在數字中間。
    let runs: Vec<&str> = token.split('_').filter(|part| !part.is_empty()).collect();
    if token.starts_with('_')
        || token.ends_with('_')
        || runs.windows(2).any(|pair| !digit(pair[0].chars().next_back()) || !digit(pair[1].chars().next()))
    {
        return None;
    }
    let text = token.replace('_', "").to_ascii_lowercase();
    let negative = text.starts_with('-');
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(&text);

    let (radix, digits) = match unsigned.get(..2) {
        Some("0x") => (16, &unsigned[2..]),
        Some("0b") if unsigned.len() > 2 => (2, &unsigned[2..]),
        _ => (10, unsigned),
    };
    let split = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    let (mut number, mut suffix) = digits.split_at(split);
    // 十六進位的 `b` 是數字；只有接在 `u`、`s` 後面才是型別，這裡自然成立。
    let mut sign = None;
    if let Some(rest) = suffix.strip_prefix(['u', 's'])
        && suffix != "s"
    {
        if rest.is_empty() {
            return None; // 只寫 `u` 不行，後面要有型別。
        }
        sign = suffix.chars().next();
        suffix = rest;
    }
    let bits = match suffix {
        "b" => Some(8),
        "s" => Some(16),
        "" | "i" => Some(32),
        "l" => Some(64),
        _ => None,
    };
    if let Some(bits) = bits
        && !number.is_empty()
        && (radix != 10 || is_integer(number))
    {
        // 十六進位和二進位預設是無號。
        let wraps = sign == Some('u') || (sign.is_none() && radix != 10);
        let magnitude = i128::from_str_radix(std::mem::take(&mut number), radix).ok()?;
        let value = if negative { -magnitude } else { magnitude };
        let half = 1i128 << (bits - 1);
        if wraps && (value < 0 || value >= half * 2) || !wraps && (value < -half || value >= half) {
            return None;
        }
        return Some(match bits {
            8 => Value::Byte(value as i8),
            16 => Value::Short(value as i16),
            32 => Value::Int(value as i32),
            _ => Value::Long(value as i64),
        });
    }
    if radix != 10 {
        return None;
    }
    if let Some(body) = text.strip_suffix('f') {
        let value: f32 = is_decimal(body, false).then(|| body.parse().ok())??;
        return value.is_finite().then_some(Value::Float(value));
    }
    // 沒有小數點、指數或字尾的是整數，前面已經處理過。
    if !text.contains(['.', 'e', 'd']) {
        return None;
    }
    let body = text.strip_suffix('d').unwrap_or(&text);
    let value: f64 = is_decimal(body, false).then(|| body.parse().ok())??;
    value.is_finite().then_some(Value::Double(value))
}

/// 陣列裡沒寫型別的數字，補上陣列的型別。十六進位和二進位預設無號。
fn with_type(token: &str, kind: char) -> String {
    let digits = token.trim_start_matches(['+', '-']);
    let untyped = |digits: &str, radix| digits.chars().all(|c| c == '_' || c.is_digit(radix));
    let prefixed = |prefix: &str| digits.get(..2).filter(|p| p.eq_ignore_ascii_case(prefix)).map(|_| &digits[2..]);
    let sign = match (prefixed("0x"), prefixed("0b")) {
        (Some(rest), _) if untyped(rest, 16) => "u",
        (_, Some(rest)) if !rest.is_empty() && untyped(rest, 2) => "u",
        _ if untyped(digits, 10) => "",
        _ => return token.into(),
    };
    match kind {
        'I' => token.into(),
        kind => format!("{token}{sign}{kind}"),
    }
}

/// `uuid(…)` 和 Java 一樣寬鬆：五段都可以少寫前導零。
fn parse_loose_uuid(text: &str) -> Option<[i32; 4]> {
    let parts: Vec<u64> = text
        .split('-')
        .map(|part| u64::from_str_radix(part, 16).ok().filter(|_| !part.starts_with('+')))
        .collect::<Option<_>>()?;
    let [a, b, c, d, e] = parts.try_into().ok()?;
    let bits = [(a, 32), (b, 16), (c, 16), (d, 16), (e, 48)]
        .iter()
        .fold(0u128, |bits, &(part, size)| bits << size | u128::from(part) & ((1 << size) - 1));
    (text.len() <= 36).then_some([(bits >> 96) as i32, (bits >> 64) as i32, (bits >> 32) as i32, bits as i32])
}

/// 帶連字號的 UUID → 四個整數。
pub(crate) fn parse_uuid(text: &str) -> Option<[i32; 4]> {
    let parts: Vec<&str> = text.split('-').collect();
    let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    if lengths != [8, 4, 4, 4, 12] || !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit())) {
        return None;
    }
    let bits = u128::from_str_radix(&parts.concat(), 16).ok()?;
    Some([(bits >> 96) as i32, (bits >> 64) as i32, (bits >> 32) as i32, bits as i32])
}

pub(crate) fn format_uuid(uuid: [i32; 4]) -> String {
    let hex: String = uuid.iter().map(|&part| format!("{:08x}", part as u32)).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// 聊天欄和指令方塊打不出來的字元：換行等控制字元，以及舊式顏色碼的「§」
///（讀碼：26.4.1 的 `StringUtil.isAllowedChatCharacter`）。
pub(crate) fn untypable(c: char) -> bool {
    c < ' ' || c == '\u{7f}' || c == '§'
}

/// 加上引號。挑選需要跳脫較少的那一種引號。
///
/// 1.21.4 以前的語法沒有 `\n` 這類跳脫，寫不出控制字元，這時回傳那個字元；「§」只能照寫，由呼叫的一方提醒。
pub(crate) fn quote(text: &str, modern: bool) -> Result<String, char> {
    let count = |c| text.matches(c).count();
    let quote = if count('"') > count('\'') { '\'' } else { '"' };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if c == quote => out.extend(['\\', c]),
            c if !untypable(c) && (!modern || !c.is_control()) => out.push(c),
            '§' if !modern => out.push(c),
            c if !modern => return Err(c),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push_str(&format!("\\x{:02x}", u32::from(c))),
        }
    }
    out.push(quote);
    Ok(out)
}

/// 已經確定只有 ID 字元的字串。
pub(crate) fn quote_id(id: &str) -> String {
    format!("\"{id}\"")
}

/// 欄位名稱，能不加引號就不加。
pub(crate) fn key(text: &str) -> String {
    let plain = text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(is_bare)
        && !matches!(text, "true" | "false");
    if plain { text.into() } else { quote_id(text) }
}

/// 最短的寫法。整數不帶小數點；其他一定有小數點，舊語法才會當成數字。
pub(crate) fn number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() <= f64::from(i32::MAX) {
        return format!("{}", value as i64);
    }
    let plain = value.to_string();
    let plain = if plain.contains('.') { plain } else { plain + ".0" };
    let short = format!("{value:e}");
    let (mantissa, exponent) = short.split_once('e').unwrap_or((&short, "0"));
    let short = if mantissa.contains('.') { short.clone() } else { format!("{mantissa}.0e{exponent}") };
    if short.len() < plain.len() { short } else { plain }
}

/// 一個數字清單。舊語法不能混用整數和小數，所以有一個是小數就全部寫成小數。
pub(crate) fn numbers(values: &[f64]) -> String {
    let mut parts: Vec<String> = values.iter().copied().map(number).collect();
    if parts.iter().any(|p| p.contains('.')) {
        parts.iter_mut().filter(|p| !p.contains('.')).for_each(|p| p.push_str(".0"));
    }
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(src: &str, modern: bool) -> Value {
        parse(src, modern).unwrap_or_else(|e| panic!("{src}：{e:?}")).value
    }

    #[test]
    fn numbers_follow_each_dialect() {
        for modern in [false, true] {
            assert_eq!(value("6", modern), Value::Int(6));
            assert_eq!(value("-2.4", modern), Value::Double(-2.4));
            assert_eq!(value("1b", modern), Value::Byte(1));
            assert_eq!(value("3S", modern), Value::Short(3));
            assert_eq!(value("4L", modern), Value::Long(4));
            assert_eq!(value(".5f", modern), Value::Float(0.5));
            assert_eq!(value("1.0e300", modern), Value::Double(1.0e300));
            assert_eq!(value("true", modern), Value::Bool(true));
            assert_eq!(value("0b", modern), Value::Byte(0));
        }
        // 舊語法：超出範圍或格式不對時當成文字。
        assert_eq!(value("300b", false), Value::Str("300b".into()));
        assert_eq!(value("1e5", false), Value::Str("1e5".into()));
        assert_eq!(value("007", false), Value::Str("007".into()));
        // 新語法。
        assert_eq!(value("1e5", true), Value::Double(1e5));
        assert_eq!(value("1_000", true), Value::Int(1000));
        assert_eq!(value("0xFF", true), Value::Int(255));
        assert_eq!(value("0xFFub", true), Value::Byte(-1));
        assert_eq!(value("0b101", true), Value::Int(5));
        assert_eq!(value("-128b", true), Value::Byte(-128));
        assert_eq!(value("1__0", true), Value::Int(10));
        assert_eq!(value("0xF_F", true), Value::Int(255));
        for bad in ["300b", "007", "1x", "2147483648", "1__", "-1ub", "5u", "1_.5", "1._5", "0x_F", "1_f"] {
            assert!(parse(bad, true).is_err(), "{bad}");
        }
    }

    #[test]
    fn strings_follow_each_dialect() {
        for modern in [false, true] {
            assert_eq!(value(r#""a\"b\\c'd""#, modern), Value::Str(r#"a"b\c'd"#.into()));
            assert_eq!(value(r#"'a"b\'c'"#, modern), Value::Str(r#"a"b'c"#.into()));
            assert_eq!(value("bare-word_1.x+", modern), Value::Str("bare-word_1.x+".into()));
            assert!(parse("\"abc", modern).is_err());
        }
        assert!(parse(r#""a\nb""#, false).is_err());
        assert_eq!(value(r#""a\nb\s\x41\u4e2d\U0001F600""#, true), Value::Str("a\nb A中😀".into()));
        assert_eq!(value(r#""\uD83D\uDE00""#, true), Value::Str("😀".into()));
        for bad in [r#""\uD83D""#, r#""\uD83Dx""#, r#""\q""#, r#""\x4""#, r#""\x中""#] {
            assert!(parse(bad, true).is_err(), "{bad}");
        }
    }

    #[test]
    fn lists_arrays_and_compounds() {
        assert!(parse("[1,\"a\"]", false).is_err());
        assert_eq!(parse("[1,\"a\"]", true).unwrap().list().unwrap().len(), 2);
        assert_eq!(value("[I;1,-2, 3 ,4]", false), Value::Array('I', vec![1, -2, 3, 4]));
        assert_eq!(value("[ B ; 1, 0xFF, -2b,]", true), Value::Array('B', vec![1, -1, -2]));
        assert_eq!(value("[L;1L,9999999999]", true), Value::Array('L', vec![1, 9999999999]));
        assert_eq!(value("[B;1b,true]", false), Value::Array('B', vec![1, 1]));
        for bad in ["[I;1,a]", "[B;300]", "[B;1b,true]", "[I;1L]", "[I;,]", "[I;1.5]", "[I;[1]]"] {
            assert!(parse(bad, true).is_err(), "{bad}");
        }
        for bad in ["[I;1b]", "[L;1]", "[B;1]", "[ I;1]", "[I ;1]"] {
            assert!(parse(bad, false).is_err(), "{bad}");
        }
        assert!(parse("[1,]", true).is_ok() && parse_loose_json("[1,]").is_err());
        assert!(parse("{a:1,}", false).is_ok() && parse_loose_json("{a:1,}").is_err());
        assert!(parse_loose_json("[{}, []]").is_ok());
        let node = parse(r#"{a:1,"b:c":{d:[{e:"x"}]},a:2,}"#, true).unwrap();
        assert_eq!(node.get("a").unwrap().int(), Some(2));
        let inner = node.get("b:c").unwrap();
        assert_eq!((inner.start, inner.end), (11, 24));
        for bad in ["{a}", "{:1}", "{a:1", "[1", "{a:1}x", "", "{a:}"] {
            assert!(parse(bad, true).is_err() && parse(bad, false).is_err(), "{bad}");
        }
        assert_eq!(value("bool(1)", true), Value::Bool(true));
        assert!(parse(&"[".repeat(100_000), true).is_err());
    }

    #[test]
    fn written_strings_read_back() {
        for text in ["王者之劍", "a\"b", "it's", r"back\slash", "\"'\\", "😀\u{7f}\u{1}\n\t\r"] {
            let modern = quote(text, true).unwrap();
            assert_eq!(value(&modern, true), Value::Str(text.into()), "{modern}");
            match quote(text, false) {
                Ok(old) => assert_eq!(value(&old, false), Value::Str(text.into()), "{old}"),
                Err(c) => assert!(c.is_control()),
            }
        }
        assert_eq!(quote("a\"b", true).unwrap(), "'a\"b'");
        assert_eq!(key("sharpness"), "sharpness");
        assert_eq!(key("a:b"), "\"a:b\"");
        assert_eq!(key("!food"), "\"!food\"");
        assert_eq!(key("1a"), "\"1a\"");
    }

    #[test]
    fn written_numbers_read_back() {
        for v in [0.0, 6.0, -2.4, 0.1, 1e-9, 1e300, 2147483647.0, 2147483648.0, -1.5e-7, 123456789.125] {
            for modern in [false, true] {
                let node = parse(&number(v), modern).unwrap();
                assert_eq!(node.number(), Some(v), "{}", number(v));
            }
        }
        assert_eq!(number(-2.4), "-2.4");
        assert_eq!(numbers(&[1.0, 2.5]), "1.0,2.5");
        assert_eq!(numbers(&[1.0, 2.0]), "1,2");
    }

    #[test]
    fn uuids_round_trip() {
        let uuid = parse_uuid("CB3F55D3-645C-4F38-A497-9C13A33DB5CF").unwrap();
        assert_eq!(uuid, [-885041709, 1683771192, -1533567981, -1556236849]);
        assert_eq!(format_uuid(uuid), "cb3f55d3-645c-4f38-a497-9c13a33db5cf");
        assert!(parse_uuid("cb3f55d3").is_none());
        assert_eq!(parse_loose_uuid("1-2-3-4-5"), Some([1, 131075, 262144, 5]));
        assert_eq!(parse_loose_uuid("CB3F55D3-645C-4F38-A497-9C13A33DB5CF"), Some(uuid));
        for bad in ["1-2-3-4", "1-2-3-4-5-6", "1-2-3-4-x", "1--3-4-5", "+1-2-3-4-5"] {
            assert!(parse_loose_uuid(bad).is_none(), "{bad}");
        }
    }
}
