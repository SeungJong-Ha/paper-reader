//! pandoc(markdown → html5) 중 변환기(clean_markdown)가 만드는 Markdown에 쓰이는 부분만 이식.
//! 확장: fenced_divs, bracketed_spans, link_attributes, header_attributes, auto_identifiers,
//! implicit_figures, fancy_lists, superscript/subscript/strikeout, smart, autolink_bare_uris,
//! all_symbols_escapable. 수식($)·표·각주·인용은 변환기가 만들지 않으므로 다루지 않는다.
//! 그림은 images에서 찾아 data: URI로 넣는다 (앱은 data: 그림만 허용).
use base64::Engine;
use std::collections::{HashMap, HashSet};

// ───────────── 문서 구조 ─────────────

#[derive(Clone, Debug, Default)]
struct Attr {
    id: String,
    classes: Vec<String>,
    kvs: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
enum Inl {
    Str(String),
    Space,
    Soft,
    Br,
    Emph(Vec<Inl>),
    Strong(Vec<Inl>),
    Sup(Vec<Inl>),
    Sub(Vec<Inl>),
    Del(Vec<Inl>),
    Code(String),
    Quoted(bool, Vec<Inl>),
    Link(Attr, Vec<Inl>, String),
    Image(Attr, Vec<Inl>, String),
    Span(Attr, Vec<Inl>),
}

#[derive(Debug)]
enum Block {
    Para(Vec<Inl>),
    Plain(Vec<Inl>),
    Figure(Attr, Attr, Vec<Inl>, String), // figure attr, img attr, caption(=alt), src
    Heading(usize, Attr, Vec<Inl>),
    Code(String),
    Div(Attr, Vec<Block>),
    Bullet(Vec<Vec<Block>>),
    Ordered(u64, &'static str, Vec<Vec<Block>>),
    Rule,
}

fn is_space_char(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn trim_inlines(mut v: Vec<Inl>) -> Vec<Inl> {
    while matches!(v.first(), Some(Inl::Space | Inl::Soft | Inl::Br)) {
        v.remove(0);
    }
    while matches!(v.last(), Some(Inl::Space | Inl::Soft | Inl::Br)) {
        v.pop();
    }
    v
}

// ───────────── 속성 {#id .class key="v"} ─────────────

/// c[i]=='{'일 때 속성을 읽음. (속성, 끝 다음 위치)
fn parse_attr(c: &[char], i: usize, end: usize) -> Option<(Attr, usize)> {
    if i >= end || c[i] != '{' {
        return None;
    }
    let mut a = Attr::default();
    let mut j = i + 1;
    loop {
        while j < end && c[j].is_whitespace() {
            j += 1;
        }
        if j >= end {
            return None;
        }
        match c[j] {
            '}' => return Some((a, j + 1)),
            '#' | '.' => {
                let k0 = c[j];
                let s = j + 1;
                j = s;
                while j < end && !c[j].is_whitespace() && c[j] != '}' && c[j] != '{' {
                    j += 1;
                }
                if j == s {
                    return None;
                }
                let w: String = c[s..j].iter().collect();
                if k0 == '#' { a.id = w } else { a.classes.push(w) }
            }
            '-' if j + 1 < end && (c[j + 1].is_whitespace() || c[j + 1] == '}') => {
                a.classes.push("unnumbered".into());
                j += 1;
            }
            ch if ch.is_alphanumeric() || ch == '_' => {
                let s = j;
                while j < end && (c[j].is_alphanumeric() || "_-:.".contains(c[j])) {
                    j += 1;
                }
                let key: String = c[s..j].iter().collect();
                if j >= end || c[j] != '=' {
                    return None;
                }
                j += 1;
                let val: String;
                if j < end && (c[j] == '"' || c[j] == '\'') {
                    let q = c[j];
                    let mut v = String::new();
                    j += 1;
                    while j < end && c[j] != q {
                        if c[j] == '\\' && j + 1 < end {
                            j += 1;
                        }
                        v.push(c[j]);
                        j += 1;
                    }
                    if j >= end {
                        return None;
                    }
                    j += 1;
                    val = v;
                } else {
                    let s = j;
                    while j < end && !c[j].is_whitespace() && c[j] != '}' {
                        j += 1;
                    }
                    val = c[s..j].iter().collect();
                }
                if key == "id" {
                    a.id = val;
                } else if key == "class" {
                    a.classes.extend(val.split_whitespace().map(String::from));
                } else {
                    a.kvs.push((key, val));
                }
            }
            _ => return None,
        }
    }
}

// ───────────── 문장 속 요소 ─────────────

const ABBREVS: &[&str] = &[
    "aet.", "aetat.", "al.", "Apr.", "Aug.", "bk.", "Bros.", "c.", "Capt.", "cf.", "ch.", "chap.", "chs.",
    "Co.", "col.", "Corp.", "cp.", "d.", "Dec.", "Dr.", "e.g.", "ed.", "eds.", "esp.", "f.", "fasc.", "Feb.",
    "ff.", "fig.", "fl.", "fol.", "fols.", "Fr.", "Gen.", "Gov.", "Hon.", "i.e.", "ill.", "Inc.", "incl.",
    "Jan.", "Jr.", "Jul.", "Jun.", "Ltd.", "M.A.", "M.D.", "Mar.", "Mr.", "Mrs.", "Ms.", "n.", "n.b.", "nn.",
    "No.", "Nov.", "Oct.", "p.", "Ph.D.", "pp.", "Pres.", "Prof.", "pt.", "q.v.", "Rep.", "Rev.", "s.v.",
    "s.vv.", "saec.", "sec.", "Sen.", "Sep.", "Sept.", "Sgt.", "Sr.", "St.", "univ.", "viz.", "vol.", "vs.",
];

/// pandoc의 URI 스킴 목록 (IANA + 비공식)
const SCHEMES: &[&str] = &[
    "aaa", "aaas", "about", "acap", "acct", "acr", "adiumxtra", "afp", "afs", "aim", "appdata", "apt",
    "attachment", "aw", "barion", "beshare", "bitcoin", "blob", "bolo", "browserext", "callto", "cap",
    "chrome", "chrome-extension", "cid", "coap", "coaps", "com-eventbrite-attendee", "content", "crid", "cvs",
    "data", "dav", "dict", "dis", "dlna-playcontainer", "dlna-playsingle", "dns", "dntp", "dtn", "dvb", "ed2k",
    "example", "facetime", "fax", "feed", "feedready", "file", "filesystem", "finger", "fish", "ftp", "geo",
    "gg", "git", "gizmoproject", "go", "gopher", "graph", "gtalk", "h323", "ham", "hcp", "http", "https",
    "hxxp", "hxxps", "hydrazone", "iax", "icap", "icon", "im", "imap", "info", "iotdisco", "ipn", "ipp",
    "ipps", "irc", "irc6", "ircs", "iris", "iris.beep", "iris.lwz", "iris.xpc", "iris.xpcs", "isostore",
    "itms", "jabber", "jar", "jms", "keyparc", "lastfm", "ldap", "ldaps", "lvlt", "magnet", "mailserver",
    "mailto", "maps", "market", "message", "mid", "mms", "modem", "mongodb", "moz", "ms-access",
    "ms-browser-extension", "ms-drive-to", "ms-enrollment", "ms-excel", "ms-gamebarservices",
    "ms-getoffice", "ms-help", "ms-infopath", "ms-media-stream-id", "ms-officeapp", "ms-project",
    "ms-powerpoint", "ms-publisher", "ms-search-repair", "ms-secondary-screen-controller",
    "ms-secondary-screen-setup", "ms-settings", "ms-settings-airplanemode", "ms-settings-bluetooth",
    "ms-settings-camera", "ms-settings-cellular", "ms-settings-cloudstorage",
    "ms-settings-connectabledevices", "ms-settings-displays-topology", "ms-settings-emailandaccounts",
    "ms-settings-language", "ms-settings-location", "ms-settings-lock", "ms-settings-nfctransactions",
    "ms-settings-notifications", "ms-settings-power", "ms-settings-privacy", "ms-settings-proximity",
    "ms-settings-screenrotation", "ms-settings-wifi", "ms-settings-workplace", "ms-spd", "ms-sttoverlay",
    "ms-transit-to", "ms-virtualtouchpad", "ms-visio", "ms-walk-to", "ms-whiteboard", "ms-whiteboard-cmd",
    "ms-word", "msnim", "msrp", "msrps", "mtqp", "mumble", "mupdate", "mvn", "news", "nfs", "ni", "nih",
    "nntp", "notes", "ocf", "oid", "opaquelocktoken", "pack", "palm", "paparazzi", "pkcs11", "platform",
    "pop", "pres", "prospero", "proxy", "psyc", "qb", "query", "redis", "rediss", "reload", "res",
    "resource", "rmi", "rsync", "rtmfp", "rtmp", "rtsp", "rtsps", "rtspu", "secondlife", "service",
    "session", "sftp", "sgn", "shttp", "sieve", "sip", "sips", "skype", "smb", "sms", "smtp", "snews",
    "snmp", "soap.beep", "soap.beeps", "soldat", "spotify", "ssh", "steam", "stun", "stuns", "submit", "svn",
    "tag", "teamspeak", "tel", "teliaeid", "telnet", "tftp", "things", "thismessage", "tip", "tn3270",
    "tool", "turn", "turns", "tv", "udp", "unreal", "urn", "ut2004", "v-event", "vemmi", "ventrilo",
    "videotex", "vnc", "view-source", "wais", "webcal", "wpid", "ws", "wss", "wtai", "wyciwyg", "xcon",
    "xcon-userid", "xfire", "xmlrpc.beep", "xmlrpc.beeps", "xmpp", "xri", "ymsgr", "z39.50", "z39.50r",
    "z39.50s", "doi", "isbn", "javascript", "pmid",
];

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => '\u{a0}',
        "copy" => '©', "reg" => '®', "trade" => '™', "mdash" => '—', "ndash" => '–', "hellip" => '…',
        "lsquo" => '‘', "rsquo" => '’', "ldquo" => '“', "rdquo" => '”', "times" => '×', "deg" => '°',
        "sect" => '§', "para" => '¶', "middot" => '·', "bull" => '•', "shy" => '\u{ad}', "laquo" => '«',
        "raquo" => '»', "euro" => '€', "pound" => '£', "yen" => '¥', "cent" => '¢', "micro" => 'µ',
        "plusmn" => '±', "le" => '≤', "ge" => '≥', "ne" => '≠', "rarr" => '→', "larr" => '←',
        _ => return None,
    })
}

/// pandoc escapeURI: 공백과 <>|"{}[]^` 만 퍼센트 인코딩
fn escape_uri(s: &str) -> String {
    let mut o = String::new();
    for ch in s.chars() {
        if ch.is_whitespace() || "<>|\"{}[]^`".contains(ch) {
            let mut b = [0u8; 4];
            for x in ch.encode_utf8(&mut b).bytes() {
                o += &format!("%{x:02X}");
            }
        } else {
            o.push(ch);
        }
    }
    o
}

struct IP<'a> {
    c: &'a [char],
    i: usize,
    end: usize,
    last_str: usize,
    in_sq: bool,
    allow_links: bool,
}

impl<'a> IP<'a> {
    fn new(c: &'a [char]) -> Self {
        IP { c, i: 0, end: c.len(), last_str: usize::MAX, in_sq: false, allow_links: true }
    }
    fn at(&self, k: usize) -> Option<char> {
        if k < self.end { Some(self.c[k]) } else { None }
    }
    fn not_after_str(&self) -> bool {
        self.last_str != self.i
    }
    fn ender_at(&self, ch: char, n: usize, p: usize) -> bool {
        if p + n > self.end || !(p..p + n).all(|k| self.c[k] == ch) {
            return false;
        }
        ch == '*' || !self.at(p + n).is_some_and(|x| x.is_alphanumeric())
    }

    fn inlines(&mut self) -> Vec<Inl> {
        let mut out = Vec::new();
        while self.i < self.end {
            out.extend(self.inline());
        }
        out
    }

    /// 범위 [s, e)를 따로 해석 (대괄호 안 등)
    fn sub(&mut self, s: usize, e: usize, allow_links: bool) -> Vec<Inl> {
        let (oi, oe, ol) = (self.i, self.end, self.allow_links);
        self.i = s;
        self.end = e;
        self.allow_links = allow_links;
        let v = trim_inlines(self.inlines());
        self.i = oi;
        self.end = oe;
        self.allow_links = ol;
        v
    }

    fn inline(&mut self) -> Vec<Inl> {
        let ch = self.c[self.i];
        let special = match ch {
            ' ' | '\t' => return self.whitespace(),
            '\n' => {
                self.i += 1;
                while self.at(self.i).is_some_and(is_space_char) {
                    self.i += 1;
                }
                return vec![Inl::Soft];
            }
            '`' => return self.code(),
            '*' | '_' => self.enclosure(ch),
            '^' => self.supsub('^'),
            '~' => self.strike().or_else(|| self.supsub('~')),
            '[' => self.bracket(),
            '!' => self.image(),
            '<' => self.autolink(),
            '\\' => self.escape(),
            '"' => return self.dquote(),
            '\'' => return self.squote(),
            '-' => self.dash(),
            '.' => self.ellipsis(),
            '&' => self.charref(),
            _ => None,
        };
        if let Some(v) = special {
            return v;
        }
        if self.allow_links {
            if let Some(v) = self.bare_url() {
                return v;
            }
        }
        if let Some(v) = self.str_() {
            return v;
        }
        self.i += 1;
        vec![Inl::Str(ch.to_string())]
    }

    fn whitespace(&mut self) -> Vec<Inl> {
        let s = self.i;
        while self.at(self.i).is_some_and(is_space_char) {
            self.i += 1;
        }
        if self.i - s >= 2 && self.at(self.i) == Some('\n') {
            self.i += 1;
            while self.at(self.i).is_some_and(is_space_char) {
                self.i += 1;
            }
            return vec![Inl::Br];
        }
        vec![Inl::Space]
    }

    fn str_(&mut self) -> Option<Vec<Inl>> {
        let s = self.i;
        let mut j = s;
        while j < self.end {
            let x = self.c[j];
            if x.is_alphanumeric() || (x == '.' && self.at(j + 1) != Some('.')) {
                j += 1;
            } else {
                break;
            }
        }
        if j == s {
            return None;
        }
        self.i = j;
        self.last_str = j;
        let w: String = self.c[s..j].iter().collect();
        if w.ends_with('.') && ABBREVS.contains(&w.as_str()) && self.at(j).is_some_and(is_space_char) {
            // 약어 뒤 공백 → 줄바꿈 없는 공백
            let ws = self.whitespace();
            if matches!(ws[..], [Inl::Space]) {
                return Some(vec![Inl::Str(w + "\u{a0}")]);
            }
            let mut v = vec![Inl::Str(w)];
            v.extend(ws);
            return Some(v);
        }
        Some(vec![Inl::Str(w)])
    }

    fn code(&mut self) -> Vec<Inl> {
        let s = self.i;
        let mut j = s;
        while self.at(j) == Some('`') {
            j += 1;
        }
        let n = j - s;
        let mut k = j;
        while k < self.end {
            if self.c[k] == '`' {
                let r = k;
                while self.at(k) == Some('`') {
                    k += 1;
                }
                if k - r == n {
                    let raw: String = self.c[j..r].iter().map(|&x| if x == '\n' { ' ' } else { x }).collect();
                    self.i = k;
                    let raw = raw.trim_start_matches([' ', '\t']).trim_end_matches([' ', '\t']).to_string();
                    return vec![Inl::Code(raw)];
                }
            } else {
                k += 1;
            }
        }
        self.i = j;
        vec![Inl::Str("`".repeat(n))]
    }

    fn enclosure(&mut self, ch: char) -> Option<Vec<Inl>> {
        if ch == '_' && !self.not_after_str() {
            return None;
        }
        let s = self.i;
        while self.at(self.i) == Some(ch) {
            self.i += 1;
        }
        let n = self.i - s;
        let run: String = std::iter::repeat_n(ch, n).collect();
        if self.at(self.i).is_some_and(is_space_char) {
            return Some(vec![Inl::Str(run)]);
        }
        Some(match n {
            3 => self.three(ch),
            2 => self.two(ch, vec![]),
            1 => self.one(ch, vec![]),
            _ => vec![Inl::Str(run)],
        })
    }

    fn one(&mut self, ch: char, prefix: Vec<Inl>) -> Vec<Inl> {
        let mut contents = prefix;
        while self.i < self.end {
            if self.ender_at(ch, 1, self.i) {
                if self.at(self.i + 1) == Some(ch) && !self.ender_at(ch, 1, self.i + 2) {
                    self.i += 2;
                    contents.extend(self.two(ch, vec![]));
                    continue;
                }
                break;
            }
            contents.extend(self.inline());
        }
        if self.ender_at(ch, 1, self.i) {
            self.i += 1;
            self.last_str = self.i;
            return vec![Inl::Emph(contents)];
        }
        let mut v = vec![Inl::Str(ch.to_string())];
        v.extend(contents);
        v
    }

    fn two(&mut self, ch: char, prefix: Vec<Inl>) -> Vec<Inl> {
        let mut contents = Vec::new();
        while self.i < self.end && !self.ender_at(ch, 2, self.i) {
            contents.extend(self.inline());
        }
        let mut all = prefix;
        all.extend(contents);
        if self.ender_at(ch, 2, self.i) {
            self.i += 2;
            self.last_str = self.i;
            return vec![Inl::Strong(all)];
        }
        let mut v = vec![Inl::Str(format!("{ch}{ch}"))];
        v.extend(all);
        v
    }

    fn three(&mut self, ch: char) -> Vec<Inl> {
        let mut contents = Vec::new();
        while self.i < self.end && !self.ender_at(ch, 1, self.i) {
            contents.extend(self.inline());
        }
        if self.ender_at(ch, 3, self.i) {
            self.i += 3;
            self.last_str = self.i;
            return vec![Inl::Strong(vec![Inl::Emph(contents)])];
        }
        if self.ender_at(ch, 2, self.i) {
            self.i += 2;
            self.last_str = self.i;
            return self.one(ch, vec![Inl::Strong(contents)]);
        }
        if self.ender_at(ch, 1, self.i) {
            self.i += 1;
            self.last_str = self.i;
            return self.two(ch, vec![Inl::Emph(contents)]);
        }
        let mut v = vec![Inl::Str(format!("{ch}{ch}{ch}"))];
        v.extend(contents);
        v
    }

    /// ^위첨자^ / ~아래첨자~ : 안에 (escape하지 않은) 공백이 있으면 안 됨
    fn supsub(&mut self, ch: char) -> Option<Vec<Inl>> {
        let (s, ls) = (self.i, self.last_str);
        self.i += 1;
        let mut contents = Vec::new();
        loop {
            match self.at(self.i) {
                Some(x) if x == ch => {
                    self.i += 1;
                    return Some(vec![if ch == '^' { Inl::Sup(contents) } else { Inl::Sub(contents) }]);
                }
                Some(x) if !(is_space_char(x) || x == '\n') => contents.extend(self.inline()),
                _ => {
                    self.i = s;
                    self.last_str = ls;
                    return None;
                }
            }
        }
    }

    fn strike(&mut self) -> Option<Vec<Inl>> {
        if !(self.at(self.i + 1) == Some('~')
            && self.at(self.i + 2).is_some_and(|x| !x.is_whitespace() && x != '~'))
        {
            return None;
        }
        let (s, ls) = (self.i, self.last_str);
        self.i += 2;
        let mut contents = Vec::new();
        loop {
            if self.at(self.i) == Some('~') && self.at(self.i + 1) == Some('~') && !contents.is_empty() {
                self.i += 2;
                return Some(vec![Inl::Del(contents)]);
            }
            match self.at(self.i) {
                None => break,
                Some(x) if is_space_char(x) || x == '\n' => {
                    // 끝 바로 앞 공백은 안 됨
                    let mut k = self.i;
                    while self.at(k).is_some_and(|y| is_space_char(y) || y == '\n') {
                        k += 1;
                    }
                    if self.at(k) == Some('~') && self.at(k + 1) == Some('~') {
                        break;
                    }
                    contents.extend(self.inline());
                }
                _ => contents.extend(self.inline()),
            }
        }
        self.i = s;
        self.last_str = ls;
        None
    }

    /// '[' 위치에서 짝 맞는 ']' 위치
    fn bracket_end(&self, s: usize) -> Option<usize> {
        let mut depth = 0;
        let mut k = s;
        while k < self.end {
            match self.c[k] {
                '\\' => k += 1,
                '`' => {
                    let r = k;
                    while self.at(k) == Some('`') {
                        k += 1;
                    }
                    let n = k - r;
                    let mut m = k;
                    let mut found = None;
                    while m < self.end {
                        if self.c[m] == '`' {
                            let q = m;
                            while self.at(m) == Some('`') {
                                m += 1;
                            }
                            if m - q == n {
                                found = Some(m);
                                break;
                            }
                        } else {
                            m += 1;
                        }
                    }
                    if let Some(m) = found {
                        k = m;
                    }
                    continue;
                }
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(k);
                    }
                }
                _ => {}
            }
            k += 1;
        }
        None
    }

    /// (url "title") → (url, 끝 다음)
    fn source(&self, p: usize) -> Option<(String, usize)> {
        if self.at(p) != Some('(') {
            return None;
        }
        let mut k = p + 1;
        while self.at(k).is_some_and(is_space_char) {
            k += 1;
        }
        let mut url = String::new();
        if self.at(k) == Some('<') {
            k += 1;
            while let Some(x) = self.at(k) {
                if x == '>' {
                    break;
                }
                url.push(x);
                k += 1;
            }
            k += 1;
        } else {
            let mut depth = 0;
            while let Some(x) = self.at(k) {
                if x.is_whitespace() || (x == ')' && depth == 0) {
                    break;
                }
                if x == '\\' && self.at(k + 1).is_some_and(|y| y.is_ascii_punctuation()) {
                    url.push(self.c[k + 1]);
                    k += 2;
                    continue;
                }
                if x == '(' {
                    depth += 1;
                } else if x == ')' {
                    depth -= 1;
                }
                url.push(x);
                k += 1;
            }
        }
        while self.at(k).is_some_and(|x| x.is_whitespace()) {
            k += 1;
        }
        if let Some(q @ ('"' | '\'')) = self.at(k) {
            k += 1;
            while self.at(k).is_some_and(|x| x != q) {
                k += 1;
            }
            k += 1;
            while self.at(k).is_some_and(|x| x.is_whitespace()) {
                k += 1;
            }
        }
        if self.at(k) != Some(')') {
            return None;
        }
        Some((escape_uri(&url), k + 1))
    }

    fn bracket(&mut self) -> Option<Vec<Inl>> {
        let s = self.i;
        let e = self.bracket_end(s)?;
        // [내용]{속성} → span
        if let Some((attr, after)) = parse_attr(self.c, e + 1, self.end) {
            let content = self.sub(s + 1, e, self.allow_links);
            self.i = after;
            return Some(vec![Inl::Span(attr, content)]);
        }
        if !self.allow_links {
            return None;
        }
        let (url, after) = self.source(e + 1)?;
        let content = self.sub(s + 1, e, false);
        let (attr, after) = parse_attr(self.c, after, self.end).unwrap_or((Attr::default(), after));
        self.i = after;
        Some(vec![Inl::Link(attr, content, url)])
    }

    fn image(&mut self) -> Option<Vec<Inl>> {
        if self.at(self.i + 1) != Some('[') {
            return None;
        }
        let s = self.i + 1;
        let e = self.bracket_end(s)?;
        let (url, after) = self.source(e + 1)?;
        let alt = self.sub(s + 1, e, self.allow_links);
        let (attr, after) = parse_attr(self.c, after, self.end).unwrap_or((Attr::default(), after));
        self.i = after;
        Some(vec![Inl::Image(attr, alt, url)])
    }

    fn autolink(&mut self) -> Option<Vec<Inl>> {
        let save = self.i;
        self.i += 1;
        if let Some((txt, href, cls)) = self.uri_or_email() {
            if self.at(self.i) == Some('>') {
                self.i += 1;
                let a = Attr { classes: vec![cls.into()], ..Default::default() };
                return Some(vec![Inl::Link(a, vec![Inl::Str(txt)], href)]);
            }
        }
        self.i = save;
        None
    }

    fn escape(&mut self) -> Option<Vec<Inl>> {
        let n = self.at(self.i + 1)?;
        if n == '\n' {
            self.i += 2;
            while self.at(self.i).is_some_and(is_space_char) {
                self.i += 1;
            }
            return Some(vec![Inl::Br]);
        }
        if n == ' ' {
            self.i += 2;
            return Some(vec![Inl::Str("\u{a0}".into())]);
        }
        if !n.is_alphanumeric() && !n.is_whitespace() {
            self.i += 2;
            return Some(vec![Inl::Str(n.to_string())]);
        }
        if n.is_ascii_alphabetic() {
            // \명령: LaTeX 원문으로 읽혀 HTML에서는 사라짐
            let mut k = self.i + 1;
            while self.at(k).is_some_and(|x| x.is_ascii_alphabetic()) {
                k += 1;
            }
            self.i = k;
            return Some(vec![]);
        }
        None
    }

    fn dquote(&mut self) -> Vec<Inl> {
        let can = self.not_after_str() && self.at(self.i + 1).is_some_and(|x| !x.is_whitespace());
        self.i += 1;
        if !can {
            return vec![Inl::Str("\u{201d}".into())];
        }
        let mut contents = Vec::new();
        while self.i < self.end && self.c[self.i] != '"' {
            contents.extend(self.inline());
        }
        if self.at(self.i) == Some('"') {
            self.i += 1;
            return vec![Inl::Quoted(true, trim_inlines(contents))];
        }
        let mut v = vec![Inl::Str("\u{201c}".into())];
        v.extend(contents);
        v
    }

    fn squote(&mut self) -> Vec<Inl> {
        let can = !self.in_sq && self.not_after_str() && self.at(self.i + 1).is_some_and(|x| !x.is_whitespace());
        if can {
            let (s, ls) = (self.i, self.last_str);
            self.i += 1;
            self.in_sq = true;
            let mut contents = Vec::new();
            let mut ok = false;
            let mut first = true;
            while self.i < self.end {
                if !first && self.c[self.i] == '\'' && !self.at(self.i + 1).is_some_and(|x| x.is_alphanumeric()) {
                    ok = true;
                    break;
                }
                first = false;
                contents.extend(self.inline());
            }
            self.in_sq = false;
            if ok {
                self.i += 1;
                return vec![Inl::Quoted(false, trim_inlines(contents))];
            }
            self.i = s + 1;
            self.last_str = ls;
            return vec![Inl::Str("\u{2019}".into())];
        }
        self.i += 1;
        vec![Inl::Str("\u{2019}".into())]
    }

    fn dash(&mut self) -> Option<Vec<Inl>> {
        if self.at(self.i + 1) != Some('-') {
            return None;
        }
        if self.at(self.i + 2) == Some('-') {
            self.i += 3;
            return Some(vec![Inl::Str("\u{2014}".into())]);
        }
        self.i += 2;
        Some(vec![Inl::Str("\u{2013}".into())])
    }

    fn ellipsis(&mut self) -> Option<Vec<Inl>> {
        if self.at(self.i + 1) == Some('.') && self.at(self.i + 2) == Some('.') {
            self.i += 3;
            return Some(vec![Inl::Str("\u{2026}".into())]);
        }
        None
    }

    fn charref(&mut self) -> Option<Vec<Inl>> {
        let mut k = self.i + 1;
        let mut name = String::new();
        while let Some(x) = self.at(k) {
            if x == ';' {
                break;
            }
            if !(x.is_ascii_alphanumeric() || x == '#') || name.len() > 32 {
                return None;
            }
            name.push(x);
            k += 1;
        }
        if self.at(k) != Some(';') {
            return None;
        }
        let ch = if let Some(h) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(h, 16).ok().and_then(char::from_u32)
        } else if let Some(d) = name.strip_prefix('#') {
            d.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            entity(&name)
        }?;
        self.i = k + 1;
        Some(vec![Inl::Str(ch.to_string())])
    }

    fn bare_url(&mut self) -> Option<Vec<Inl>> {
        let save = self.i;
        if let Some((txt, href, cls)) = self.uri_or_email() {
            let a = Attr { classes: vec![cls.into()], ..Default::default() };
            return Some(vec![Inl::Link(a, vec![Inl::Str(txt)], href)]);
        }
        self.i = save;
        None
    }

    fn uri_or_email(&mut self) -> Option<(String, String, &'static str)> {
        let save = self.i;
        if let Some(u) = self.uri() {
            return Some((u.clone(), escape_uri(&u), "uri"));
        }
        self.i = save;
        if let Some(e) = self.email() {
            return Some((e.clone(), escape_uri(&format!("mailto:{e}")), "email"));
        }
        self.i = save;
        None
    }

    fn uri(&mut self) -> Option<String> {
        let c = self.c;
        let s = self.i;
        // 스킴: 가장 긴 것
        let mut k = s;
        while self.at(k).is_some_and(|x| x.is_ascii_alphanumeric() || "+.-".contains(x)) {
            k += 1;
        }
        let mut best = None;
        for e in (s + 1..=k).rev() {
            let sc: String = c[s..e].iter().collect::<String>().to_lowercase();
            if SCHEMES.contains(&sc.as_str()) && self.at(e) == Some(':') {
                best = Some(e);
                break;
            }
        }
        let e = best?;
        let mut p = e + 1;
        if self.at(p).is_some_and(|x| x == '*' || x == '_' || x == ']') {
            return None;
        }
        let word = |x: char| x.is_alphanumeric() || "#$%+/@\\_-&=".contains(x);
        let start = p;
        loop {
            let q = p;
            // (…) {…} […] 안의 덩어리 하나
            if let Some(o) = self.at(p) {
                let close = match o {
                    '(' => Some(')'),
                    '{' => Some('}'),
                    '[' => Some(']'),
                    _ => None,
                };
                if let Some(cl) = close {
                    if let Some(m) = self.uri_chunk(p + 1, &word) {
                        if self.at(m) == Some(cl) {
                            p = m + 1;
                            continue;
                        }
                    }
                }
            }
            if let Some(m) = self.uri_chunk(p, &word) {
                p = m;
            }
            if p == q {
                break;
            }
        }
        if p == start {
            return None;
        }
        if self.at(p) == Some('/') {
            p += 1;
        }
        self.i = p;
        Some(c[s..p].iter().collect())
    }

    /// uriChunk 하나: 단어 글자들 | %XX | 문장부호(뒤에 단어 글자가 올 때)
    fn uri_chunk(&self, p: usize, word: &dyn Fn(char) -> bool) -> Option<usize> {
        let mut k = p;
        while self.at(k).is_some_and(word) {
            k += 1;
        }
        if k > p {
            return Some(k);
        }
        let x = self.at(p)?;
        if x == '%' && self.at(p + 1).is_some_and(|y| y.is_ascii_hexdigit()) {
            let mut k = p + 1;
            while self.at(k).is_some_and(|y| y.is_ascii_hexdigit()) {
                k += 1;
            }
            return Some(k);
        }
        // punct: ','들 또는 (공백, <, > 아닌) 한 글자, 뒤에 단어 글자나 %XX
        let mut k = p;
        if x == ',' {
            while self.at(k) == Some(',') {
                k += 1;
            }
        } else if !x.is_whitespace() && x != '<' && x != '>' {
            k += 1;
        } else {
            return None;
        }
        let nx = self.at(k)?;
        if word(nx) || (nx == '%' && self.at(k + 1).is_some_and(|y| y.is_ascii_hexdigit())) {
            return Some(k);
        }
        None
    }

    fn email(&mut self) -> Option<String> {
        let c = self.c;
        let s = self.i;
        let punct = |x: char| "!\"#$%&'*+-/=?^_{|}~;".contains(x);
        let mut k = s;
        // mailbox: emailWord ('.' emailWord)*
        loop {
            if !self.at(k).is_some_and(|x| x.is_alphanumeric()) {
                return None;
            }
            k += 1;
            while self.at(k).is_some_and(|x| x.is_alphanumeric() || punct(x)) {
                k += 1;
            }
            if self.at(k) == Some('.') && self.at(k + 1).is_some_and(|x| x.is_alphanumeric()) {
                k += 1;
                continue;
            }
            break;
        }
        if self.at(k) != Some('@') {
            return None;
        }
        k += 1;
        // domain: subdomain ('.' subdomain)*
        let sub = |k: usize| -> Option<usize> {
            let mut m = k;
            loop {
                match self.at(m) {
                    Some(x) if x.is_alphanumeric() => m += 1,
                    Some('-') if self.at(m + 1).is_some_and(|y| y.is_alphanumeric()) => m += 1,
                    _ => break,
                }
            }
            if m > k { Some(m) } else { None }
        };
        k = sub(k)?;
        while self.at(k) == Some('.') {
            match sub(k + 1) {
                Some(m) => k = m,
                None => break,
            }
        }
        self.i = k;
        Some(c[s..k].iter().collect())
    }
}

fn parse_inlines(text: &str) -> Vec<Inl> {
    let c: Vec<char> = text.chars().collect();
    let mut p = IP::new(&c);
    meld(trim_inlines(p.inlines()))
}

/// pandoc Builder가 이어 붙일 때 하는 병합: 붙은 Str·공백, 같은 종류의 강조·첨자를 하나로
fn meld(v: Vec<Inl>) -> Vec<Inl> {
    let mut out: Vec<Inl> = Vec::with_capacity(v.len());
    for x in v {
        let x = match x {
            Inl::Emph(c) => Inl::Emph(meld(c)),
            Inl::Strong(c) => Inl::Strong(meld(c)),
            Inl::Sup(c) => Inl::Sup(meld(c)),
            Inl::Sub(c) => Inl::Sub(meld(c)),
            Inl::Del(c) => Inl::Del(meld(c)),
            Inl::Quoted(d, c) => Inl::Quoted(d, meld(c)),
            Inl::Link(a, c, u) => Inl::Link(a, meld(c), u),
            Inl::Image(a, c, u) => Inl::Image(a, meld(c), u),
            Inl::Span(a, c) => Inl::Span(a, meld(c)),
            o => o,
        };
        let Some(last) = out.pop() else {
            out.push(x);
            continue;
        };
        let joined = |a: Vec<Inl>, b: Vec<Inl>| meld(a.into_iter().chain(b).collect());
        match (last, x) {
            (Inl::Space, Inl::Space) => out.push(Inl::Space),
            (Inl::Space, Inl::Soft) | (Inl::Soft, Inl::Space) | (Inl::Soft, Inl::Soft) => out.push(Inl::Soft),
            (Inl::Space | Inl::Soft | Inl::Br, Inl::Br) | (Inl::Br, Inl::Space | Inl::Soft) => out.push(Inl::Br),
            (Inl::Str(a), Inl::Str(b)) => out.push(Inl::Str(a + &b)),
            (Inl::Emph(a), Inl::Emph(b)) => out.push(Inl::Emph(joined(a, b))),
            (Inl::Strong(a), Inl::Strong(b)) => out.push(Inl::Strong(joined(a, b))),
            (Inl::Sup(a), Inl::Sup(b)) => out.push(Inl::Sup(joined(a, b))),
            (Inl::Sub(a), Inl::Sub(b)) => out.push(Inl::Sub(joined(a, b))),
            (Inl::Del(a), Inl::Del(b)) => out.push(Inl::Del(joined(a, b))),
            (a, b) => {
                out.push(a);
                out.push(b);
            }
        }
    }
    out
}

// ───────────── 블록 ─────────────

fn is_blank(l: &str) -> bool {
    l.chars().all(|c| c == ' ' || c == '\t')
}

fn fence_open(l: &str) -> Option<(char, usize)> {
    let t = l.trim_start_matches(' ');
    if l.len() - t.len() > 3 {
        return None;
    }
    let ch = t.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let n = t.chars().take_while(|&x| x == ch).count();
    if n < 3 {
        return None;
    }
    if ch == '`' && t[n..].contains('`') {
        return None;
    }
    Some((ch, n))
}

fn fence_close(l: &str, ch: char, n: usize) -> bool {
    let t = l.trim_start_matches(' ');
    let m = t.chars().take_while(|&x| x == ch).count();
    m >= n && is_blank(&t[m..])
}

fn div_close(l: &str) -> bool {
    let t = l.trim_start_matches(' ');
    l.len() - t.len() <= 3 && t.starts_with(":::") && is_blank(t.trim_start_matches(':'))
}

fn div_open(l: &str) -> Option<Attr> {
    let t = l.trim_start_matches(' ');
    if l.len() - t.len() > 3 || !t.starts_with(":::") {
        return None;
    }
    let r = t.trim_start_matches(':').trim_start_matches([' ', '\t']);
    if r.is_empty() {
        return None;
    }
    let c: Vec<char> = r.chars().collect();
    let (attr, k) = if c[0] == '{' {
        parse_attr(&c, 0, c.len())?
    } else {
        let k = c.iter().position(|x| x.is_whitespace()).unwrap_or(c.len());
        (Attr { classes: vec![c[..k].iter().collect()], ..Default::default() }, k)
    };
    let rest: String = c[k..].iter().collect();
    if !rest.trim_matches([' ', '\t']).trim_matches(':').trim_matches([' ', '\t']).is_empty() {
        return None;
    }
    Some(attr)
}

fn is_hrule(l: &str) -> bool {
    let t = l.trim_start_matches(' ');
    if l.len() - t.len() > 3 {
        return false;
    }
    let Some(ch) = t.chars().next() else { return false };
    if !"*-_".contains(ch) {
        return false;
    }
    t.chars().all(|x| x == ch || x == ' ' || x == '\t') && t.chars().filter(|&x| x == ch).count() >= 3
}

#[derive(Clone, Copy, PartialEq)]
enum LStyle {
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}
#[derive(Clone, Copy, PartialEq)]
enum Delim {
    Period,
    OneParen,
    TwoParens,
}

fn roman_value(s: &str) -> Option<u64> {
    let up = s.to_ascii_uppercase();
    let val = |c| match c {
        'I' => 1, 'V' => 5, 'X' => 10, 'L' => 50, 'C' => 100, 'D' => 500, 'M' => 1000, _ => 0,
    };
    let v: Vec<u64> = up.chars().map(val).collect();
    if v.is_empty() || v.contains(&0) {
        return None;
    }
    let mut t = 0i64;
    for k in 0..v.len() {
        if k + 1 < v.len() && v[k] < v[k + 1] { t -= v[k] as i64 } else { t += v[k] as i64 }
    }
    // 표준 표기만 인정
    if t <= 0 || to_roman(t as u64) != up {
        return None;
    }
    Some(t as u64)
}

fn to_roman(mut n: u64) -> String {
    let t = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"),
        (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let mut s = String::new();
    for (v, r) in t {
        while n >= v {
            s += r;
            n -= v;
        }
    }
    s
}

/// 번호 부분 문자열 → (값, 형식). want가 있으면 그 형식만
fn parse_num(s: &str, want: Option<LStyle>) -> Option<(u64, LStyle)> {
    let order = [LStyle::Decimal, LStyle::LowerRoman /*romanOne*/, LStyle::LowerAlpha, LStyle::LowerRoman, LStyle::UpperAlpha, LStyle::UpperRoman];
    if let Some(w) = want {
        return match w {
            LStyle::Decimal => (!s.is_empty() && s.chars().all(|c| c.is_ascii_digit())).then(|| (s.parse().ok(), w)).and_then(|(v, w)| v.map(|v| (v, w))),
            LStyle::LowerAlpha => (s.len() == 1 && s.chars().all(|c| c.is_ascii_lowercase())).then(|| ((s.as_bytes()[0] - b'a' + 1) as u64, w)),
            LStyle::UpperAlpha => (s.len() == 1 && s.chars().all(|c| c.is_ascii_uppercase())).then(|| ((s.as_bytes()[0] - b'A' + 1) as u64, w)),
            LStyle::LowerRoman => (s.chars().all(|c| "ivxlcdm".contains(c))).then(|| roman_value(s)).flatten().map(|v| (v, w)),
            LStyle::UpperRoman => (s.chars().all(|c| "IVXLCDM".contains(c))).then(|| roman_value(s)).flatten().map(|v| (v, w)),
        };
    }
    if s == "i" {
        return Some((1, LStyle::LowerRoman));
    }
    if s == "I" {
        return Some((1, LStyle::UpperRoman));
    }
    for st in order.into_iter().skip(2).chain([LStyle::Decimal]) {
        if let Some(r) = parse_num(s, Some(st)) {
            return Some(r);
        }
    }
    let _ = order[0];
    None
}

/// 번호 목록 표시: (값, 형식, 구분, 내용 시작 바이트)
fn ordered_marker(l: &str, want: Option<(LStyle, Delim)>) -> Option<(u64, LStyle, Delim, usize)> {
    let t = l.trim_start_matches(' ');
    let ind = l.len() - t.len();
    if ind > 3 {
        return None;
    }
    if t.starts_with("p. ") && t[3..].starts_with(|c: char| c.is_ascii_digit()) {
        return None; // 쪽 번호 "p. 5"
    }
    let (num_s, delim, mlen) = if let Some(r) = t.strip_prefix('(') {
        let e = r.find(')')?;
        (&r[..e], Delim::TwoParens, e + 2)
    } else {
        let e = t.find(['.', ')'])?;
        (&t[..e], if &t[e..e + 1] == "." { Delim::Period } else { Delim::OneParen }, e + 1)
    };
    if num_s.is_empty() || num_s.len() > 12 || !num_s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let (num, style) = match want {
        Some((st, d)) => {
            if d != delim {
                return None;
            }
            parse_num(num_s, Some(st))?
        }
        None => parse_num(num_s, None)?,
    };
    let rest = &t[mlen..];
    let two = delim == Delim::Period
        && (style == LStyle::UpperAlpha || (style == LStyle::UpperRoman && [1, 5, 10, 50, 100, 500, 1000].contains(&num)));
    if two {
        if !(rest.starts_with("  ") || rest.starts_with('\t') || rest.starts_with(" \t")) {
            return None;
        }
    } else if !(rest.starts_with([' ', '\t']) || rest.is_empty()) {
        return None;
    }
    Some((num, style, delim, ind + mlen))
}

fn bullet_marker(l: &str) -> Option<usize> {
    let t = l.trim_start_matches(' ');
    let ind = l.len() - t.len();
    if ind > 3 || is_hrule(l) {
        return None;
    }
    let ch = t.chars().next()?;
    if !"*+-".contains(ch) {
        return None;
    }
    let rest = &t[1..];
    if rest.starts_with([' ', '\t']) || rest.is_empty() {
        return Some(ind + 1);
    }
    None
}

fn list_start(l: &str) -> bool {
    bullet_marker(l).is_some() || ordered_marker(l, None).is_some()
}

fn heading(l: &str) -> Option<(usize, String)> {
    let n = l.chars().take_while(|&c| c == '#').count();
    if n == 0 || n > 6 {
        return None;
    }
    let rest = &l[n..];
    if rest.starts_with(['.', ')']) {
        return None;
    }
    if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    Some((n, rest.to_string()))
}

struct BP<'a> {
    lines: Vec<&'a str>,
}

impl<'a> BP<'a> {
    /// lines[i..end] 의 블록들. in_div: 이 범위가 div 안인지, in_list: 목록 항목 안인지,
    /// last_blank: 범위 끝 뒤에 빈 줄이 있는 셈인지 (마지막 문단 Para/Plain 결정)
    fn blocks(&self, mut i: usize, end: usize, in_div: bool, in_list: bool, last_blank: bool) -> Vec<Block> {
        let mut out = Vec::new();
        while i < end {
            let l = self.lines[i];
            if is_blank(l) {
                i += 1;
                continue;
            }
            // 코드 블록
            if let Some((ch, n)) = fence_open(l) {
                let mut j = i + 1;
                while j < end && !fence_close(self.lines[j], ch, n) {
                    j += 1;
                }
                out.push(Block::Code(self.lines[i + 1..j.min(end)].join("\n")));
                i = (j + 1).min(end);
                continue;
            }
            // div
            if let Some(attr) = div_open(l) {
                let mut depth = 1;
                let mut j = i + 1;
                while j < end {
                    if div_open(self.lines[j]).is_some() {
                        depth += 1;
                    } else if div_close(self.lines[j]) {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    j += 1;
                }
                if j < end {
                    out.push(Block::Div(attr, self.blocks(i + 1, j, true, false, true)));
                    i = j + 1;
                    continue;
                }
            }
            if let Some((lv, rest)) = heading(l) {
                let (attr, inl) = parse_heading(&rest);
                out.push(Block::Heading(lv, attr, inl));
                i += 1;
                continue;
            }
            if is_hrule(l) {
                out.push(Block::Rule);
                i += 1;
                continue;
            }
            if list_start(l) {
                i = self.list(i, end, &mut out);
                continue;
            }
            // 문단
            let mut j = i + 1;
            while j < end {
                let n = self.lines[j];
                if is_blank(n) || fence_open(n).is_some() || (in_div && div_close(n)) || (in_list && list_start(n)) {
                    break;
                }
                j += 1;
            }
            let text = self.lines[i..j].join("\n");
            let inl = parse_inlines(&text);
            let para = if j < end {
                let n = self.lines[j];
                is_blank(n) || fence_open(n).is_some() || (in_div && div_close(n))
            } else {
                last_blank
            };
            if para {
                if let [Inl::Image(a, alt, src)] = &inl[..] {
                    if !alt.is_empty() {
                        let mut img = a.clone();
                        let fig = Attr { id: std::mem::take(&mut img.id), ..Default::default() };
                        out.push(Block::Figure(fig, img, alt.clone(), src.clone()));
                        i = j;
                        continue;
                    }
                }
                out.push(Block::Para(inl));
            } else {
                out.push(Block::Plain(inl));
            }
            i = j;
        }
        out
    }

    fn list(&self, mut i: usize, end: usize, out: &mut Vec<Block>) -> usize {
        let first = self.lines[i];
        let ord = ordered_marker(first, None);
        let want = ord.map(|(_, s, d, _)| (s, d));
        let mut items: Vec<Vec<Block>> = Vec::new();
        loop {
            let l = self.lines[i];
            let cstart = match want {
                Some(w) => ordered_marker(l, Some(w)).map(|m| m.3),
                None => bullet_marker(l),
            };
            let Some(cs) = cstart else { break };
            let content = l[cs..].trim_start_matches([' ', '\t']);
            // 항목 줄들: 첫 줄 + 빈 줄 전까지 (다른 목록 표시·코드 울타리 전까지)
            let mut lines: Vec<&str> = vec![content];
            let mut j = i + 1;
            while j < end {
                let n = self.lines[j];
                if is_blank(n) || list_start(n) || fence_open(n).is_some() {
                    break;
                }
                lines.push(n);
                j += 1;
            }
            let mut blank = false;
            while j < end && is_blank(self.lines[j]) {
                blank = true;
                j += 1;
            }
            if j >= end {
                blank = true; // pandoc은 문서 끝에 빈 줄을 덧붙여 읽음
            }
            let sub = BP { lines };
            items.push(sub.blocks(0, sub.lines.len(), false, true, blank));
            i = j;
            if i >= end {
                break;
            }
        }
        // compactify: 마지막 항목만 Para이고 다른 곳에 Para가 없으면 Plain으로
        let paras = |v: &Vec<Block>| v.iter().filter(|b| matches!(b, Block::Para(_))).count();
        if let Some(last) = items.last() {
            if matches!(last.last(), Some(Block::Para(_)))
                && items[..items.len() - 1].iter().map(paras).sum::<usize>() == 0
                && paras(last) == 1
            {
                let last = items.last_mut().unwrap();
                if let Some(Block::Para(v)) = last.pop() {
                    last.push(Block::Plain(v));
                }
            }
        }
        out.push(match ord {
            Some((start, st, _, _)) => {
                let ty = match st {
                    LStyle::Decimal => "1",
                    LStyle::LowerAlpha => "a",
                    LStyle::UpperAlpha => "A",
                    LStyle::LowerRoman => "i",
                    LStyle::UpperRoman => "I",
                };
                Block::Ordered(start, ty, items)
            }
            None => Block::Bullet(items),
        });
        i
    }
}

/// 제목 줄: 끝의 #들과 {속성} 떼기
fn parse_heading(rest: &str) -> (Attr, Vec<Inl>) {
    let c: Vec<char> = rest.chars().collect();
    let n = c.len();
    // 내용이 끝나는 가장 이른 위치 p: 나머지가 #* 공백* {속성}? 공백* 이면 닫는 부분
    for p in 0..=n {
        if p > 0 && p < n && !matches!(c[p], '#' | ' ' | '\t' | '{') {
            continue;
        }
        let mut k = p;
        while k < n && c[k] == '#' {
            k += 1;
        }
        while k < n && is_space_char(c[k]) {
            k += 1;
        }
        let mut attr = Attr::default();
        if k < n && c[k] == '{' {
            match parse_attr(&c, k, n) {
                Some((a, e)) => {
                    attr = a;
                    k = e;
                }
                None => continue,
            }
        }
        while k < n && is_space_char(c[k]) {
            k += 1;
        }
        if k == n {
            let text: String = c[..p].iter().collect();
            return (attr, parse_inlines(&text));
        }
    }
    (Attr::default(), parse_inlines(rest))
}

// ───────────── HTML 쓰기 ─────────────

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            // pandoc: 그림 문자로 보이지 않게 텍스트 표시 선택자를 붙임
            '\u{21a9}' | '\u{2194}' if !matches!(it.peek(), Some('\u{fe0e}' | '\u{fe0f}')) => {
                o.push(ch);
                o.push('\u{fe0e}');
            }
            '&' => o += "&amp;",
            '<' => o += "&lt;",
            '>' => o += "&gt;",
            _ => o.push(ch),
        }
    }
    o
}
fn esc_plain(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn esc_attr(s: &str) -> String {
    esc_plain(s).replace('"', "&quot;")
}

fn stringify(v: &[Inl]) -> String {
    let mut s = String::new();
    for x in v {
        match x {
            Inl::Str(t) | Inl::Code(t) => s += t,
            Inl::Space | Inl::Soft | Inl::Br => s.push(' '),
            Inl::Quoted(d, c) => {
                s.push(if *d { '\u{201c}' } else { '\u{2018}' });
                s += &stringify(c);
                s.push(if *d { '\u{201d}' } else { '\u{2019}' });
            }
            Inl::Emph(c) | Inl::Strong(c) | Inl::Sup(c) | Inl::Sub(c) | Inl::Del(c) | Inl::Span(_, c)
            | Inl::Link(_, c, _) | Inl::Image(_, c, _) => s += &stringify(c),
        }
    }
    s
}

/// pandoc auto_identifiers
fn ident(v: &[Inl]) -> String {
    let s = stringify(v).to_lowercase();
    let f: String = s.chars().filter(|&c| c.is_alphanumeric() || "_-.".contains(c) || c.is_whitespace()).collect();
    let words: Vec<&str> = f.split_whitespace().collect();
    let id = words.join("-");
    id.trim_start_matches(|c: char| !c.is_alphabetic()).to_string()
}

struct W<'a> {
    images: &'a HashMap<String, Vec<u8>>,
    ids: HashSet<String>,
}

impl W<'_> {
    fn attrs(&self, a: &Attr) -> String {
        let mut s = String::new();
        if !a.id.is_empty() {
            s += &format!(" id=\"{}\"", esc_attr(&a.id));
        }
        if !a.classes.is_empty() {
            s += &format!(" class=\"{}\"", esc_attr(&a.classes.join(" ")));
        }
        for (k, v) in &a.kvs {
            s += &format!(" {}=\"{}\"", k, esc_attr(v));
        }
        s
    }

    fn src(&self, url: &str) -> String {
        let name = url.strip_prefix("img/").unwrap_or(url);
        match self.images.get(name) {
            Some(b) => {
                let mime = if name.ends_with(".jpg") || name.ends_with(".jpeg") { "image/jpeg" } else { "image/png" };
                format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(b))
            }
            None => url.to_string(),
        }
    }

    fn img(&self, a: &Attr, alt: &[Inl], url: &str) -> String {
        let alt_s = stringify(alt);
        let alt_a = if alt_s.is_empty() { String::new() } else { format!(" alt=\"{}\"", esc_attr(&alt_s)) };
        format!("<img src=\"{}\"{}{} />", esc_attr(&self.src(url)), self.attrs(a), alt_a)
    }

    fn inl(&self, v: &[Inl]) -> String {
        let mut s = String::new();
        for x in v {
            match x {
                Inl::Str(t) => s += &esc(t),
                Inl::Space => s.push(' '),
                Inl::Soft => s.push('\n'),
                Inl::Br => s += "<br />\n",
                Inl::Emph(c) => s += &format!("<em>{}</em>", self.inl(c)),
                Inl::Strong(c) => s += &format!("<strong>{}</strong>", self.inl(c)),
                Inl::Sup(c) => s += &format!("<sup>{}</sup>", self.inl(c)),
                Inl::Sub(c) => s += &format!("<sub>{}</sub>", self.inl(c)),
                Inl::Del(c) => s += &format!("<del>{}</del>", self.inl(c)),
                Inl::Code(t) => s += &format!("<code>{}</code>", esc_plain(t)),
                Inl::Quoted(true, c) => s += &format!("\u{201c}{}\u{201d}", self.inl(c)),
                Inl::Quoted(false, c) => s += &format!("\u{2018}{}\u{2019}", self.inl(c)),
                Inl::Link(a, c, u) => s += &format!("<a href=\"{}\"{}>{}</a>", esc_attr(u), self.attrs(a), self.inl(c)),
                Inl::Image(a, alt, u) => s += &self.img(a, alt, u),
                Inl::Span(a, c) => s += &format!("<span{}>{}</span>", self.attrs(a), self.inl(c)),
            }
        }
        s
    }

    fn blocks(&mut self, v: &[Block]) -> String {
        let mut s = String::new();
        for b in v {
            match b {
                Block::Para(c) => s += &format!("<p>{}</p>\n", self.inl(c)),
                Block::Plain(c) => s += &format!("{}\n", self.inl(c)),
                Block::Figure(fa, ia, alt, u) => {
                    s += &format!(
                        "<figure{}>\n{}\n<figcaption aria-hidden=\"true\">{}</figcaption>\n</figure>\n",
                        self.attrs(fa),
                        self.img(ia, alt, u),
                        self.inl(alt)
                    )
                }
                Block::Heading(lv, a, c) => {
                    let mut a = a.clone();
                    if a.id.is_empty() {
                        let base = ident(c);
                        let base = if base.is_empty() { "section".to_string() } else { base };
                        let mut id = base.clone();
                        let mut k = 1;
                        while self.ids.contains(&id) {
                            id = format!("{base}-{k}");
                            k += 1;
                        }
                        a.id = id;
                    }
                    self.ids.insert(a.id.clone());
                    s += &format!("<h{lv}{}>{}</h{lv}>\n", self.attrs(&a), self.inl(c));
                }
                Block::Code(t) => s += &format!("<pre><code>{}</code></pre>\n", esc_plain(t)),
                Block::Div(a, c) => s += &format!("<div{}>\n{}</div>\n", self.attrs(a), self.blocks(c)),
                Block::Bullet(items) => {
                    s += "<ul>\n";
                    for it in items {
                        s += &format!("<li>{}</li>\n", self.blocks(it).trim_end());
                    }
                    s += "</ul>\n";
                }
                Block::Ordered(start, ty, items) => {
                    let st = if *start != 1 { format!(" start=\"{start}\"") } else { String::new() };
                    s += &format!("<ol{st} type=\"{ty}\">\n");
                    for it in items {
                        s += &format!("<li>{}</li>\n", self.blocks(it).trim_end());
                    }
                    s += "</ol>\n";
                }
                Block::Rule => s += "<hr />\n",
            }
        }
        s
    }
}

/// clean_markdown 결과 → 앱이 가져오는 HTML 문서 (그림은 data: URI)
pub fn render_html(md: &str, title: &str, images: &HashMap<String, Vec<u8>>) -> String {
    let md = md.replace("\r\n", "\n").replace('\t', "    ");
    let lines: Vec<&str> = md.split('\n').collect();
    let bp = BP { lines };
    let blocks = bp.blocks(0, bp.lines.len(), false, false, true);
    // 먼저 명시된 제목 id를 모아 두지 않음: pandoc도 앞에서부터 차례로 등록
    let mut w = W { images, ids: HashSet::new() };
    let body = w.blocks(&blocks);
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{}</title>\n</head>\n<body>\n{}</body>\n</html>\n",
        esc(title),
        body
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(md: &str) -> String {
        let s = render_html(md, "t", &HashMap::new());
        let b = &s[s.find("<body>\n").unwrap() + 7..s.find("</body>").unwrap()];
        b.trim_end().to_string()
    }

    // 기대값은 pandoc 3.14 출력 (markdown+tex_math_dollars+autolink_bare_uris-citations)
    #[test]
    fn pandoc_parity() {
        assert_eq!(h("![](img/a.png){#fig-1}"), r#"<p><img src="img/a.png" id="fig-1" /></p>"#);
        assert_eq!(
            h("![x y](img/a.png){#f .im}"),
            "<figure id=\"f\">\n<img src=\"img/a.png\" class=\"im\" alt=\"x y\" />\n<figcaption aria-hidden=\"true\">x y</figcaption>\n</figure>"
        );
        assert_eq!(h("(2) a\n\n(3) b"), "<ol start=\"2\" type=\"1\">\n<li><p>a</p></li>\n<li><p>b</p></li>\n</ol>");
        assert_eq!(h("10) x"), "<ol start=\"10\" type=\"1\">\n<li>x</li>\n</ol>");
        assert_eq!(h("M. S. Jadidi"), "<p>M. S. Jadidi</p>");
        assert_eq!(h("ii) r"), "<ol start=\"2\" type=\"i\">\n<li>r</li>\n</ol>");
        assert_eq!(
            h("***both*** and *a **b** c* and ***a** b*"),
            "<p><strong><em>both</em></strong> and <em>a <strong>b</strong> c</em> and <em><strong>a</strong>\nb</em></p>"
                .replace('\n', " ")
        );
        assert_eq!(h("**P1 P*****n***"), "<p><strong>P1 P<em>n</em></strong></p>");
        assert_eq!(h("x\"y\" a'b 'q' \"u"), "<p>x\u{201d}y\u{201d} a\u{2019}b \u{2018}q\u{2019} \u{201c}u</p>");
        assert_eq!(h("e.g. this and -- ---..."), "<p>e.g.\u{a0}this and \u{2013} \u{2014}\u{2026}</p>");
        assert_eq!(
            h("see https://w.org/x_(y)), me@x.org."),
            "<p>see <a href=\"https://w.org/x_(y)\" class=\"uri\">https://w.org/x_(y)</a>), <a href=\"mailto:me@x.org\" class=\"email\">me@x.org</a>.</p>"
        );
        assert_eq!(h("^a\\ b^ ~s~ ~~d~~ 2~3 a ~~ b"), "<p><sup>a\u{a0}b</sup> <sub>s</sub> <del>d</del> 2~3 a <sub></sub> b</p>");
        assert_eq!(h("## Intro {#sec-1}\n\n## Intro\n\n## 3.2 The *Big* One\n\n## Intro"),
            "<h2 id=\"sec-1\">Intro</h2>\n<h2 id=\"intro\">Intro</h2>\n<h2 id=\"the-big-one\">3.2 The <em>Big</em> One</h2>\n<h2 id=\"intro-1\">Intro</h2>");
        assert_eq!(h("::: eq\n![](e.png){style=\"w\"}[(3)]{.eqnum}\n:::"),
            "<div class=\"eq\">\n<p><img src=\"e.png\" style=\"w\" /><span class=\"eqnum\">(3)</span></p>\n</div>");
        assert_eq!(h("```\na < b\n  c\n```"), "<pre><code>a &lt; b\n  c</code></pre>");
        assert_eq!(h("[]{#ref-1}\\[1\\] A [x](#r) \u{2194}"), "<p><span id=\"ref-1\"></span>[1] A <a href=\"#r\">x</a> \u{2194}\u{fe0e}</p>");
    }

    #[test]
    fn no_panic_on_junk() {
        let junk = ["*", "**", "***", "_", "[", "![", "](", "{#", "~", "^", "`", "``", "\\", "'", "\"", "<", "&", "&#;",
            "https:", "a@", "@b.c", "(", "1.", "A.", "- ", ":::", "::: x", "```", "#", "{", "}", "]", "|", "--", "..."];
        let mut seed = 7u64;
        for _ in 0..3000 {
            let mut s = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let k = (seed >> 33) as usize;
                s += junk[k % junk.len()];
                s += ["", " ", "\n", "\n\n", "x", "é"][(k / 64) % 6];
            }
            let _ = render_html(&s, "t", &HashMap::new());
            let _ = crate::clean::clean_markdown(&s, "t");
        }
    }
}
