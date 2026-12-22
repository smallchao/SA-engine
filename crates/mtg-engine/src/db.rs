use mtg_meter::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::card::CardDef;

/// 卡牌库：按牌名取编译好的定义，第一次用到才读脚本；牌会产生的衍生物一并读好挂在定义上。
/// 以后换成构建期编译好的二进制卡牌库（启动不读 3.4 万个脚本）；接口不变。
pub struct CardDb {
    root: Option<PathBuf>,
    texts: HashMap<String, String>,
    token_texts: HashMap<String, String>,
    /// 玩家自制的牌（DIY）的牌名：读脚本、进牌名索引，但不进随机造牌的候选池
    custom: mtg_meter::HashSet<String>,
    defs: HashMap<String, Result<Arc<CardDef>, String>>,
    /// 牌名 → 脚本文件：按名字换算的文件名对不上时（双面、分割、带标点的名字）才建起来
    index: std::cell::OnceCell<HashMap<String, PathBuf>>,
    /// 折叠键 → 正式牌名（撞名的是 None）：精确对不上时才建
    folded: std::cell::OnceCell<HashMap<String, Option<String>>>,
    /// 全目录每个脚本的摘要（建牌名索引与牌名表用）：第一次要用时读存盘的索引，目录变了才重扫 3.5 万个脚本
    scripts: std::cell::OnceCell<Vec<ScriptEntry>>,
    /// 测试给的系列数据原文（Forge editions 的格式）
    edition_texts: Vec<String>,
    /// 牌名 → 边框颜色：第一次读牌时扫一遍系列数据建起来
    borders: std::cell::OnceCell<HashMap<String, crate::card::Border>>,
}

impl CardDb {
    /// Forge 的 cardsfolder 布局：`<首字母>/<小写下划线名>.txt`；衍生物在同级的 tokenscripts 目录。
    pub fn from_dir(root: impl Into<PathBuf>) -> CardDb {
        let root: PathBuf = root.into();
        // 照抄别的牌那一面（CopyFaceFrom）时由这里给原文
        let r = root.clone();
        crate::card::script::copy_face::set_face_source(move |name| {
            let stem = script_stem(name);
            let first = stem.chars().next()?;
            let dir = r.join(first.to_string());
            if let Ok(t) = std::fs::read_to_string(dir.join(format!("{stem}.txt"))) {
                return Some(t);
            }
            // 分割牌、双面牌的一半：文件名是两半连起来的
            let line = format!("Name:{name}");
            std::fs::read_dir(&dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{stem}_"))).find_map(|e| {
                let t = std::fs::read_to_string(e.path()).ok()?;
                t.lines().any(|l| l.trim() == line).then_some(t)
            })
        });
        CardDb { root: Some(root), texts: HashMap::default(), token_texts: HashMap::default(), custom: Default::default(), defs: HashMap::default(), index: std::cell::OnceCell::new(), folded: std::cell::OnceCell::new(), scripts: std::cell::OnceCell::new(), edition_texts: vec![], borders: std::cell::OnceCell::new() }
    }

    /// 直接给脚本原文（测试用），牌名取脚本里的 `Name:`。
    pub fn from_texts<'a>(scripts: impl IntoIterator<Item = &'a str>) -> CardDb {
        let mut texts = HashMap::default();
        for s in scripts {
            if let Some(name) = s.lines().find_map(|l| l.trim().strip_prefix("Name:")) {
                texts.insert(name.trim().to_string(), s.to_string());
            }
            // 分割牌整张的名字是「左 // 右」（709.4）
            if s.lines().any(|l| l.trim() == "AlternateMode:Split") {
                let names: Vec<&str> = s.lines().filter_map(|l| l.trim().strip_prefix("Name:")).map(str::trim).collect();
                texts.insert(names.join(" // "), s.to_string());
            }
        }
        let copy = texts.clone();
        crate::card::script::copy_face::set_face_source(move |name| copy.get(name).cloned());
        CardDb { root: None, texts, token_texts: HashMap::default(), custom: Default::default(), defs: HashMap::default(), index: std::cell::OnceCell::new(), folded: std::cell::OnceCell::new(), scripts: std::cell::OnceCell::new(), edition_texts: vec![], borders: std::cell::OnceCell::new() }
    }

    /// 测试用：登记一个系列（Forge editions 文件的原文），牌的边框按它推。
    pub fn add_edition(&mut self, text: &str) {
        self.edition_texts.push(text.to_string());
        self.borders = std::cell::OnceCell::new();
        self.defs.clear();
    }

    /// 登记一张玩家自制的牌（脚本原文）。同名的官方牌被它盖住：调用方负责先查撞名。
    /// 返回登记进去的牌名（多面牌每一面各一条，分割牌整张名也算）。
    pub fn add_custom_card(&mut self, script: &str) -> Vec<String> {
        let mut names: Vec<String> = script.lines().filter_map(|l| l.trim().strip_prefix("Name:")).map(|n| n.trim().to_string()).collect();
        if script.lines().any(|l| l.trim() == "AlternateMode:Split") && names.len() > 1 {
            names.push(names.join(" // "));
        }
        // 多面牌：定义按第一面的名字取，各面名字另外指向同一份原文（照抄那一面时用）
        for n in &names {
            self.texts.insert(n.clone(), script.to_string());
            self.custom.insert(n.clone());
        }
        self.defs.clear();
        self.folded = std::cell::OnceCell::new();
        names
    }

    /// 登记一个衍生物脚本。
    pub fn add_token_script(&mut self, script: &str, text: &str) {
        self.token_texts.insert(script.to_string(), text.to_string());
    }

    pub fn get(&mut self, name: &str) -> Result<Arc<CardDef>, String> {
        if let Some(r) = self.defs.get(name) {
            return r.clone();
        }
        let result = self.load(name);
        self.defs.insert(name.to_string(), result.clone());
        result
    }

    fn load(&self, name: &str) -> Result<Arc<CardDef>, String> {
        let text = self.card_text(name)?;
        let mut def = CardDef::parse(&text).map_err(|u| format!("{name} 暂不支持：{}", u.0))?;
        def.border = self.border_of(&def);
        for f in &mut def.faces {
            Arc::make_mut(f).border = def.border;
        }
        for script in def.token_scripts() {
            let token = self.load_token(&script).map_err(|e| format!("{name} 暂不支持：衍生物 {script}：{e}"))?;
            def.tokens.insert(script, Arc::new(token));
        }
        self.add_named_tokens(&text, &mut def);
        // 多面牌的每一面上堆叠、进战场时都是独立的定义，衍生物表各给一份
        let tokens = def.tokens.clone();
        for f in &mut def.faces {
            Arc::make_mut(f).tokens = tokens.clone();
        }
        Ok(Arc::new(def))
    }

    /// 全卡池的牌名索引（说出牌名用）：只读每个脚本的名字、类别、费用、颜色；
    /// 顺带列出模拟器支持范围内每张牌的牌名（随机造牌的候选池）。
    pub fn name_index(&self) -> crate::interact::NameIndex {
        let mut idx = crate::interact::NameIndex::default();
        let mut add = |t: &str| {
            let outside = not_for_play(t);
            for (n, f) in crate::interact::NameFacts::from_script(t) {
                idx.faces.entry(n).or_insert(crate::interact::NameFacts { outside, ..f });
            }
            if !outside {
                if let Some(n) = whole_card_name(t) {
                    idx.pool.push(n);
                }
            }
        };
        for t in self.texts.values() {
            add(t);
        }
        for e in self.scripts() {
            for (n, f) in crate::interact::NameFacts::from_script(&e.slim) {
                idx.faces.entry(n).or_insert(crate::interact::NameFacts { outside: e.outside, ..f });
            }
            if !e.outside {
                if let Some(n) = whole_card_name(&e.slim) {
                    idx.pool.push(n);
                }
            }
        }
        // 目录遍历与哈希表的顺序不固定：排好序，同一个种子才抽到同一张
        idx.pool.retain(|n| !self.custom.contains(n));
        idx.pool.sort();
        idx.pool.dedup();
        idx
    }

    /// 牌名 → 脚本文件：每个 `Name:`（多面牌的每一面）都登记，分割牌另登记「左 // 右」（709.4）。
    fn index(&self) -> &HashMap<String, PathBuf> {
        self.index.get_or_init(|| {
            let mut map = HashMap::default();
            let Some(root) = &self.root else { return map };
            for e in self.scripts() {
                let t = &e.slim;
                let names: Vec<&str> = t.lines().filter_map(|l| l.strip_prefix("Name:")).map(str::trim).collect();
                if t.lines().any(|l| l == "AlternateMode:Split") && names.len() > 1 {
                    map.entry(names.join(" // ")).or_insert_with(|| root.join(&e.path));
                }
                for n in names {
                    map.entry(n.to_string()).or_insert_with(|| root.join(&e.path));
                }
            }
            // 宇宙内名（Arvinox, the Mind Flail）也指向同一个脚本：套牌里写牌面上印的名字照样开得了局。
            // 正式牌名优先，撞名的不登记
            for e in self.scripts() {
                for flavor in e.slim.lines().filter_map(|l| l.strip_prefix(FLAVOR_NAME_LINE)).map(str::trim) {
                    if !flavor.is_empty() {
                        map.entry(flavor.to_string()).or_insert_with(|| root.join(&e.path));
                    }
                }
            }
            map
        })
    }

    /// 全目录的脚本摘要：先读存盘的索引（目录指纹对得上才用），对不上就扫一遍再存盘。
    fn scripts(&self) -> &Vec<ScriptEntry> {
        self.scripts.get_or_init(|| match &self.root {
            Some(root) => script_index::load_or_scan(root),
            None => vec![],
        })
    }

    /// 牌的边框颜色：取最新的印次（Forge 默认的卡图偏好 LATEST_ART_ALL_EDITIONS）所在系列的边框；
    /// 基本地总是黑边（照 Forge）；系列数据里找不到的按黑边。
    fn border_of(&self, def: &CardDef) -> crate::card::Border {
        use crate::card::{Border, CardType, Supertype};
        if def.types.has_supertype(Supertype::Basic) && def.types.has(CardType::Land) {
            return Border::Black;
        }
        let map = self.borders.get_or_init(|| {
            let mut texts: Vec<String> = self.edition_texts.clone();
            if let Some(dir) = self.root.as_ref().and_then(|r| r.parent()).map(|p| p.join("editions")) {
                let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
                files.sort();
                texts.extend(files.iter().filter_map(|f| std::fs::read_to_string(f).ok()));
            }
            edition_borders(&texts)
        });
        let first = def.faces.first().map(|f| f.name.as_str());
        map.get(&def.name).or_else(|| first.and_then(|n| map.get(n))).copied().unwrap_or_default()
    }

    /// 牌的脚本原文（给外部决策者读牌用：困难 AI 按 Forge 脚本的写法认效果）。
    pub fn script_text(&self, name: &str) -> Option<String> {
        self.card_text(name).ok()
    }

    /// 按牌名找脚本原文（按牌名复制出衍生物时用）。
    fn card_text(&self, name: &str) -> Result<String, String> {
        // Forge 原版脚本里写错的数据按牌面改正（card::script::errata）
        self.card_text_raw(name).map(|t| crate::card::script::errata::apply(name, t))
    }

    fn card_text_raw(&self, name: &str) -> Result<String, String> {
        if let Some(t) = self.texts.get(name) {
            return Ok(t.clone());
        }
        let Some(root) = self.root.as_ref() else {
            return self.folded_official(name).and_then(|official| self.texts.get(official)).cloned().ok_or_else(|| format!("找不到 {name} 的脚本"));
        };
        let stem = script_stem(name);
        let first = stem.chars().next().ok_or_else(|| format!("牌名为空：{name}"))?;
        match std::fs::read_to_string(root.join(first.to_string()).join(format!("{stem}.txt"))) {
            Ok(t) => Ok(t),
            Err(_) => {
                let found = match self.index().get(name) {
                    Some(found) => found,
                    // 变音符、标点写法不同（`Æther Vial`、弯引号、`jötun grunt`）：按折叠键认回正式牌名
                    None => match self.folded_official(name) {
                        Some(official) if self.texts.contains_key(official) => return Ok(self.texts[official].clone()),
                        official => official.and_then(|official| self.index().get(official)).ok_or_else(|| format!("找不到 {name} 的脚本"))?,
                    },
                };
                std::fs::read_to_string(found).map_err(|e| format!("读 {} 失败：{e}", found.display()))
            }
        }
    }

    /// 折叠键对上的正式牌名（测试给的原文、目录里的脚本都算）；两张牌折叠后撞了就不认。
    fn folded_official(&self, name: &str) -> Option<&str> {
        let folded = self.folded.get_or_init(|| {
            let mut map: HashMap<String, Option<String>> = HashMap::default();
            for official in self.texts.keys().chain(self.root.is_some().then(|| self.index().keys()).into_iter().flatten()) {
                map.entry(folded_name_key(official))
                    .and_modify(|current| {
                        if current.as_deref() != Some(official.as_str()) {
                            *current = None;
                        }
                    })
                    .or_insert_with(|| Some(official.clone()));
            }
            map
        });
        folded.get(&folded_name_key(name))?.as_deref()
    }

    /// 套牌、起手里写的牌名 → 正式牌名：只在两者折叠后相同、写法不同时改（`Aether Vial` 写成 `Æther Vial`）；
    /// 读不了或本来就对的原样返回。
    pub fn official_name(&mut self, name: &str) -> String {
        match self.get(name) {
            Ok(def) if def.name != name && folded_name_key(&def.name) == folded_name_key(name) => def.name.clone(),
            _ => name.to_string(),
        }
    }

    /// 按衍生物脚本名取定义（开发者模式产生衍生物、局面文件里的 `t:脚本名`）。
    pub fn token(&self, script: &str) -> Result<Arc<CardDef>, String> {
        self.load_token(script).map(Arc::new)
    }

    /// 脚本里写了名字、按结构走没收到的衍生物（藏在防止伤害、延迟触发等效果深处的）也读进来：
    /// 收不到的话结算时找不到它是什么，一个都不产生、也不报错（弄墨成盾）
    fn add_named_tokens(&self, text: &str, def: &mut CardDef) {
        for name in named_tokens(text) {
            if !def.tokens.contains_key(name) {
                if let Ok(t) = self.load_token(name) {
                    def.tokens.insert(name.to_string(), Arc::new(t));
                }
            }
        }
    }

    fn load_token(&self, script: &str) -> Result<CardDef, String> {
        self.load_token_at(script, 0)
    }

    /// 地城（衍生物脚本）的房间还会产生衍生物：多读一层。
    fn load_token_at(&self, script: &str, depth: usize) -> Result<CardDef, String> {
        let text = match self.token_texts.get(script) {
            Some(t) => t.clone(),
            // 按牌名复制的衍生物（card::fxp）：读那张牌的脚本
            None if script.starts_with(crate::card::effects::params::CARD_TOKEN) => self.card_text(&script[crate::card::effects::params::CARD_TOKEN.len()..])?,
            None => {
                let root = self.root.as_ref().ok_or("没有衍生物目录")?;
                let dir = root.parent().ok_or("没有衍生物目录")?.join("tokenscripts");
                std::fs::read_to_string(dir.join(format!("{script}.txt"))).map_err(|e| e.to_string())?
            }
        };
        // X/X 的衍生物（`PT:*/*`）攻防由产生它的效果给（TokenPower$），先按 0/0 读
        let mut def = match CardDef::parse(&text) {
            Err(u) if u.0 == "可变攻防（*）" => CardDef::parse(&text.replace("PT:*/*", "PT:0/0").replace("PT:*/", "PT:0/")),
            r => r,
        }
        .map_err(|u| u.0)?;
        let nested = def.token_scripts();
        // 衍生物还会产生衍生物（孵出鲸鱼的鱼、再孵出海妖……）：一层层读下去；脚本里没有自己生自己的，深度只防写错
        if !nested.is_empty() && depth > 8 {
            return Err("衍生物嵌套太深".into());
        }
        for s in nested {
            let t = self.load_token_at(&s, depth + 1).map_err(|e| format!("{s}：{e}"))?;
            def.tokens.insert(s, Arc::new(t));
        }
        Ok(def)
    }
}

/// 脚本原文里 `TokenScript$ 甲,乙` 写到的衍生物脚本名。
fn named_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split("TokenScript$").skip(1).flat_map(|rest| rest.split(['|', '\n']).next().unwrap_or("").split(',')).map(str::trim).filter(|s| !s.is_empty())
}

/// 联动牌在「宇宙内」重印时印的名字（如 Mind Flayer, the Shadow 的 Arvinox, the Mind Flail）。
const FLAVOR_NAME_LINE: &str = "Variant:UniversesWithin:FlavorName:";

/// 一个脚本的摘要：相对卡牌目录的路径、是否在模拟器范围外、只留认牌名要用的几行。
pub(crate) struct ScriptEntry {
    path: PathBuf,
    outside: bool,
    slim: String,
}

/// 脚本索引存盘（照 Forge 那样启动不读 3.5 万个脚本）。放在 `ARCANE_CACHE_DIR`（缺省系统临时目录），
/// 文件名按卡牌目录的路径区分；目录指纹＝每个文件的相对路径、大小、修改时间，只列目录不读内容。
/// 读不到、格式版本或指纹对不上都当没有，重扫一遍再写；写失败不影响本次使用。
///
/// 安装包另带一份打包时建好的索引（卡牌目录旁的 `cardsfolder-native-index.json`，`write_bundled_index` 生成）：
/// 刚装好的 3.4 万个小文件第一次被读时杀毒软件要逐个扫，旧电脑上单线程现扫要好几分钟，开局就一直卡在「正在启动规则引擎」。
/// 随包索引的指纹只按相对路径与大小算（安装器不保留修改时间）。都对不上才现扫，现扫多线程并行。
mod script_index {
    use super::{not_for_play, ScriptEntry};
    use std::path::{Path, PathBuf};

    type Rows = (u64, Vec<(String, bool, String)>);

    /// 摘要里留的行、判范围外的规则改了就加一（6：加了套路角色行 `Roles:`；7：角色加了自磨 SELF_MILL；8：加了招牌词行 `Marks:`；10：角色加了加速、复活、回收、检索、指示物、弃牌、复制；12：招牌词补新能力词、加做衍生物的 token:）
    /// 13：范围外也算上引擎读不懂的脚本（[`not_for_play`]）；引擎新支持了一批牌也加一，否则本机缓存还把它们当读不懂
    /// 14：判定前先套勘误、接上 CopyFaceFrom 的来源（13 把 23 张预备牌误判成读不懂）
    /// 15：支持了双打（Double team）
    const VERSION: u32 = 15;
    const KEEP: [&str; 11] = [
        "Name:",
        "Types:",
        "ManaCost:",
        "Colors:",
        "AlternateMode:",
        "DeckHints:",
        "DeckNeeds:",
        "DeckHas:",
        "K:",
        "AI:RemoveDeck:All",
        super::FLAVOR_NAME_LINE,
    ];

    /// 脚本摘成几行：留 [`KEEP`] 里的行，每一面的异能行折成一行 `Roles:<位>`（套路角色，见 interact::role），
    /// 异能行与 Oracle 里的招牌词（能力词、关键字动作，见 interact::marks）折成一行 `Marks:<词>,<词>`
    fn slim(text: &str) -> String {
        use crate::interact::{marks, role, MARKS_LINE, ROLES_LINE};
        let mut out: Vec<String> = Vec::new();
        let mut roles = 0u16;
        let mut found: Vec<&str> = Vec::new();
        let flush = |out: &mut Vec<String>, roles: &mut u16, found: &mut Vec<&str>| {
            if *roles != 0 {
                out.push(format!("{ROLES_LINE}{roles}"));
                *roles = 0;
            }
            if !found.is_empty() {
                out.push(format!("{MARKS_LINE}{}", found.join(",")));
                found.clear();
            }
        };
        for l in text.lines().map(str::trim) {
            if l.starts_with("Name:") {
                flush(&mut out, &mut roles, &mut found);
            }
            if KEEP.iter().any(|k| l.starts_with(k)) {
                out.push(l.to_string());
            } else {
                roles |= role::of_line(l);
                for m in marks::of_line(l) {
                    if !found.contains(&m) {
                        found.push(m);
                    }
                }
            }
        }
        flush(&mut out, &mut roles, &mut found);
        out.join("\n")
    }

    fn fnv(h: &mut u64, bytes: &[u8]) {
        for b in bytes {
            *h ^= *b as u64;
            *h = h.wrapping_mul(0x100_0000_01b3);
        }
    }

    /// 列出目录下所有文件（相对路径排好序）和整个目录的两种指纹：本机缓存用的（带修改时间）、随包索引用的（只看路径与大小）。
    fn listing(root: &Path) -> (Vec<PathBuf>, u64, u64) {
        let mut files: Vec<(PathBuf, u64, u128)> = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(e.path());
                    continue;
                }
                let rel = e.path().strip_prefix(root).map(Path::to_path_buf).unwrap_or_else(|_| e.path());
                let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                files.push((rel, meta.len(), mtime));
            }
        }
        files.sort();
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut portable = h;
        fnv(&mut h, &VERSION.to_le_bytes());
        fnv(&mut portable, &VERSION.to_le_bytes());
        for (p, len, mtime) in &files {
            fnv(&mut h, p.to_string_lossy().as_bytes());
            fnv(&mut h, &len.to_le_bytes());
            fnv(&mut h, &mtime.to_le_bytes());
            fnv(&mut portable, portable_path(p).as_bytes());
            fnv(&mut portable, &len.to_le_bytes());
        }
        (files.into_iter().map(|f| f.0).collect(), h, portable)
    }

    /// 相对路径一律用 `/`：Windows 上打的包 Mac、Linux 也用
    fn portable_path(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    fn bundled_file(root: &Path) -> Option<PathBuf> {
        let name = root.file_name()?.to_string_lossy().into_owned();
        Some(root.parent()?.join(format!("{name}-native-index.json")))
    }

    fn read_rows(file: &Path) -> Option<Rows> {
        serde_json::from_slice::<Rows>(&std::fs::read(file).ok()?).ok()
    }

    fn entries_of(rows: Vec<(String, bool, String)>) -> Vec<ScriptEntry> {
        rows.into_iter().map(|(p, outside, slim)| ScriptEntry { path: PathBuf::from(p), outside, slim }).collect()
    }

    /// 逐个读脚本摘成几行；分几条线程并行读（每个文件第一次被打开时杀毒软件要扫，单线程最慢），结果按文件顺序。
    fn scan(root: &Path, files: Vec<PathBuf>) -> Vec<ScriptEntry> {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 16);
        let chunk = files.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            let parts: Vec<_> = files
                .chunks(chunk)
                .map(|part| {
                    // 编译牌脚本有递归，栈给足（默认 2MB）
                    std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(s, move || {
                        // 编译预备牌要照抄别的牌（CopyFaceFrom）：来源是每条线程各挂一份，这里建一下才挂上
                        let _face_source = super::CardDb::from_dir(root);
                        part.iter()
                            .filter_map(|rel| {
                                let t = std::fs::read_to_string(root.join(rel)).ok()?;
                                Some(ScriptEntry { outside: not_for_play(&t), slim: slim(&t), path: rel.clone() })
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .expect("开扫牌脚本的线程");
            parts.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        })
    }

    /// 先写临时文件再改名：几个进程同时建索引也不会读到写了一半的
    fn write_rows(file: &Path, fp: u64, entries: &[ScriptEntry], path: impl Fn(&Path) -> String) -> std::io::Result<()> {
        let rows: Vec<(String, bool, &str)> = entries.iter().map(|e| (path(&e.path), e.outside, e.slim.as_str())).collect();
        let bytes = serde_json::to_vec(&(fp, rows)).map_err(std::io::Error::other)?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, file).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// 打包时用：扫一遍卡牌目录，把随包索引写到目录旁。返回写到哪、收了几个脚本。
    pub(super) fn write_bundled(root: &Path) -> std::io::Result<(PathBuf, usize)> {
        let file = bundled_file(root).ok_or_else(|| std::io::Error::other("卡牌目录没有上一级"))?;
        let (files, _, portable) = listing(root);
        let entries = scan(root, files);
        write_rows(&file, portable, &entries, portable_path)?;
        Ok((file, entries.len()))
    }

    fn cache_file(root: &Path) -> PathBuf {
        let dir = std::env::var_os("ARCANE_CACHE_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let abs = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        fnv(&mut h, abs.to_string_lossy().as_bytes());
        dir.join(format!("arcane-card-index-{h:016x}.json"))
    }

    pub(super) fn load_or_scan(root: &Path) -> Vec<ScriptEntry> {
        let (files, fp, portable) = listing(root);
        let file = cache_file(root);
        if let Some((f, rows)) = read_rows(&file) {
            if f == fp {
                return entries_of(rows);
            }
        }
        if let Some((f, rows)) = bundled_file(root).and_then(|b| read_rows(&b)) {
            if f == portable {
                return entries_of(rows);
            }
        }
        let started = std::time::Instant::now();
        let entries = scan(root, files);
        eprintln!("[card-index] 现扫 {} 个牌脚本用了 {} ms（没有可用的索引存盘）", entries.len(), started.elapsed().as_millis());
        let _ = write_rows(&file, fp, &entries, |p| p.to_string_lossy().into_owned());
        entries
    }
}

/// 打包时生成随包的脚本索引（写在卡牌目录旁），装好后第一次开局不用现扫全部脚本。返回写到哪、收了几个脚本。
pub fn write_bundled_script_index(cardsfolder: &std::path::Path) -> std::io::Result<(PathBuf, usize)> {
    script_index::write_bundled(cardsfolder)
}

/// 模拟器支持范围之外的牌：时空、魔王、阴谋、游乐、奇械这几种赛制的牌，与炼金（A- 重平衡版、线上专属机制）。
/// 覆盖统计不计它们，随机造牌也不从里面抽。先锋化身（有先锋玩法）、地城（构筑牌的探索地城要用）算在内。
pub fn outside_simulator(t: &str) -> bool {
    let types = t.lines().find_map(|l| l.strip_prefix("Types:")).unwrap_or("");
    let name = t.lines().find_map(|l| l.strip_prefix("Name:")).unwrap_or("");
    name.starts_with("A-")
        // 炼金（线上专属）机制里还没做的：开补充包召现、按对手各选的牌召现
        // （永久改动、寻获、强度、双打、棱彩、召现、轮抓、专精已支持，见 crate::digital 与 effects::objects 的 MakeCard）
        || conjure_by_choice(t)
        // 组装奇械、打开游乐设施的牌（奇械、游乐机制整体不支持）
        || ["$ AssembleContraption", "$ OpenAttraction"].iter().any(|k| t.contains(k))
        || sticker_script(t)
        // 能造出开包的牌（Booster Tutor，开包机制不支持）来施放的：Ersta 从一串牌名里选一张造出来施放
        || t.contains("ChooseFromList$") && t.contains("Booster Tutor")
        || types.split_whitespace().any(|w| matches!(w, "Plane" | "Phenomenon" | "Scheme" | "Conspiracy" | "Attraction" | "Contraption"))
}

/// 不进补充包、奖励、系统组的牌：范围外的，加上引擎读不懂的（炼金系列里有几十张）。编译只在建索引时做一次，开局不多花时间。
fn not_for_play(t: &str) -> bool {
    if outside_simulator(t) {
        return true;
    }
    // 和开局读牌（CardDb::load）同一口径：先套勘误再编译
    let name = t.lines().find_map(|l| l.strip_prefix("Name:")).map_or("", str::trim);
    CardDef::parse(&crate::card::script::errata::apply(name, t.to_string())).is_err()
}

/// 引擎还不认的召现：开补充包（`Booster$`）、按各人选的牌召（`DefinedName$ ChosenMap`）、`Name$ NamedCard`（见 effects::objects 的 MakeCard）。
fn conjure_by_choice(t: &str) -> bool {
    t.lines().filter(|l| l.contains("$ MakeCard")).any(|l| {
        let param = |k: &str| l.split('|').find_map(|p| p.trim().strip_prefix(k)).map(str::trim);
        param("Booster$").is_some() || param("Name$") == Some("NamedCard")
    })
}

/// 时空、现象（时空竞逐的时空牌）：随机造牌不抽，但要读得进来。
pub fn planar_script(t: &str) -> bool {
    t.lines().find_map(|l| l.strip_prefix("Types:")).is_some_and(|ty| ty.split_whitespace().any(|w| matches!(w, "Plane" | "Phenomenon")))
}

/// 覆盖统计与脚本校验计入的牌：普通支持范围内的牌，加上引擎已支持的时空/现象、魔王（Scheme）、贴纸（Stickers）与炼金重平衡（A-）。
/// 这些额外类别仍由 `outside_simulator` 拦在随机造牌/补充包候选池之外，但引擎完整支持加载与结算。
pub fn supported_in_coverage(t: &str) -> bool {
    if !outside_simulator(t) {
        return true;
    }
    if conjure_by_choice(t)
        || ["$ AssembleContraption", "$ OpenAttraction"].iter().any(|k| t.contains(k))
        || (t.contains("ChooseFromList$") && t.contains("Booster Tutor"))
    {
        return false;
    }
    let types = t.lines().find_map(|l| l.strip_prefix("Types:")).unwrap_or("");
    if types.split_whitespace().any(|w| matches!(w, "Conspiracy" | "Attraction" | "Contraption")) {
        return false;
    }
    let name = t.lines().find_map(|l| l.strip_prefix("Name:")).unwrap_or("");
    planar_script(t)
        || sticker_script(t)
        || name.starts_with("A-")
        || types.split_whitespace().any(|w| w == "Scheme")
}

/// 贴纸（Unfinity）牌：贴纸页、往永久物上贴贴纸的、看贴纸的。整套机制不做：对局里不收，牌库里也不列。
/// 注意不要按裸子串 `"Sticker"` 误杀 MTGO 改版 `"Name Sticker" Goblin`（它只掷 d20 产红费，不涉及贴纸机制）。
pub fn sticker_script(t: &str) -> bool {
    [
        "Types:Stickers",
        "K:StickerSheet",
        "$ PutSticker",
        "Mode$ StickerPlaced",
        "StickerUniqueVowels",
        "StickerPower",
        "StickerToughness",
        "CardStickers",
        "StickersPlaced",
        "StickerCount",
        "MoveSticker",
        "stickered",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// 一张牌在对局外的牌名：第一面的名字；分割牌是「左 // 右」（709.4）。只照抄别的牌拼成的脚本没有自己的名字。
pub fn whole_card_name(t: &str) -> Option<String> {
    let names: Vec<&str> = t.lines().filter_map(|l| l.trim().strip_prefix("Name:")).map(str::trim).collect();
    if t.lines().any(|l| l.trim() == "AlternateMode:Split") && names.len() > 1 {
        return Some(names.join(" // "));
    }
    names.first().map(|n| n.to_string())
}

/// 对局中按牌名拿牌的定义（按说出的牌名复制、从全卡池随机造牌）：卡牌库连同全卡池牌名索引，由比赛层开局装进局面。
/// 读过的定义缓存在卡牌库里；克隆局面只多一个 Arc。读没读过不影响结果，局面仍然确定。
pub struct CardLibrary {
    db: std::sync::Mutex<CardDb>,
    pub index: Arc<crate::interact::NameIndex>,
}

impl CardLibrary {
    pub fn new(db: CardDb) -> CardLibrary {
        let index = Arc::new(db.name_index());
        CardLibrary { db: std::sync::Mutex::new(db), index }
    }

    /// 按牌名取定义；没有这张牌或引擎读不懂时为 None。
    pub fn get(&self, name: &str) -> Option<Arc<CardDef>> {
        self.with_db(|db| db.get(name).ok())
    }

    /// 牌的脚本原文；没有这张牌的脚本为 None。
    pub fn script_text(&self, name: &str) -> Option<String> {
        self.with_db(|db| db.script_text(name))
    }

    /// 按衍生物脚本名取定义；没有或读不懂时为 None。
    pub fn token(&self, script: &str) -> Option<Arc<CardDef>> {
        self.with_db(|db| db.token(script).ok())
    }

    /// 一次读一批牌的脚本：多线程直接读文件。开机后第一次读要等硬盘和杀毒扫描，上万份一张张读会卡很久。
    /// 读不到的（写法不同、自创牌）不在结果里，调用方退回 [`Self::script_text`]。
    pub fn script_texts(&self, names: &[String]) -> std::collections::HashMap<String, String> {
        let (root, wanted) = self.with_db(|db| (db.root.clone(), names.iter().filter(|n| !db.texts.contains_key(n.as_str())).cloned().collect::<Vec<String>>()));
        let Some(root) = root else { return Default::default() };
        if wanted.is_empty() {
            return Default::default();
        }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
        let root = &root;
        std::thread::scope(|scope| {
            let workers: Vec<_> = wanted
                .chunks(wanted.len().div_ceil(threads))
                .map(|chunk| {
                    scope.spawn(move || {
                        let mut out = Vec::with_capacity(chunk.len());
                        for name in chunk {
                            let stem = script_stem(name);
                            let Some(first) = stem.chars().next() else { continue };
                            if let Ok(text) = std::fs::read_to_string(root.join(first.to_string()).join(format!("{stem}.txt"))) {
                                out.push((name.clone(), crate::card::script::errata::apply(name, text)));
                            }
                        }
                        out
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
        })
    }

    /// 借卡牌库用（比赛层读套牌）。
    pub fn with_db<R>(&self, f: impl FnOnce(&mut CardDb) -> R) -> R {
        let mut db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut db)
    }
}

impl std::fmt::Debug for CardLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CardLibrary({} 个牌名)", self.index.faces.len())
    }
}

/// 读 Forge 的系列数据：每张牌取日期最新的那个印次所在系列的边框（同一天的取先读到的）。
/// 牌表行是「收藏号 稀有度 牌名 @画师」；衍生物、附属表、说明类的小节不算印次。
fn edition_borders(texts: &[String]) -> HashMap<String, crate::card::Border> {
    use crate::card::Border;
    let mut best: HashMap<String, (String, Border)> = HashMap::default();
    for t in texts {
        let mut date = String::new();
        let mut border = Border::Black;
        let mut section = String::new();
        let mut names: Vec<&str> = Vec::new();
        for line in t.lines() {
            let line = line.trim();
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.to_lowercase();
                continue;
            }
            if section == "metadata" {
                if let Some(d) = line.strip_prefix("Date=") {
                    date = d.trim().to_string();
                } else if let Some(b) = line.strip_prefix("Border=") {
                    border = match b.trim().to_lowercase().as_str() {
                        "white" => Border::White,
                        "silver" => Border::Silver,
                        "gold" => Border::Gold,
                        _ => Border::Black,
                    };
                }
                continue;
            }
            if line.is_empty() || line.contains('=') || matches!(section.as_str(), "" | "tokens" | "other" | "walkertypes" | "creaturetypes") {
                continue;
            }
            let body = line.split(" @").next().unwrap_or(line).trim();
            let mut words = body.splitn(3, ' ');
            let (a, b, rest) = (words.next().unwrap_or(""), words.next().unwrap_or(""), words.next().unwrap_or(""));
            // 收藏号带数字，稀有度是一个字母
            if a.chars().any(|c| c.is_ascii_digit()) && b.len() == 1 && !rest.is_empty() {
                names.push(rest);
            }
        }
        for n in names {
            if best.get(n).map_or(true, |(d, _)| *d < date) {
                best.insert(n.to_string(), (date.clone(), border));
            }
        }
    }
    best.into_iter().map(|(n, (_, b))| (n, b)).collect()
}

/// 牌名折叠键：去变音符、`æ`→`ae`、只留字母数字。全仓只有这一份：桌面端导入套牌（decks::card_names）也调它。
pub fn folded_name_key(name: &str) -> String {
    let fold = name_fold_table();
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if let Some(base) = fold.get(&c) {
            out.push_str(base);
        }
    }
    out
}

/// 变音字母 → 基本字母（`æ`→`ae`）：只有 `name-fold.json` 一份，界面的牌名搜索 import 的也是它。
pub fn name_fold_table() -> &'static std::collections::HashMap<char, String> {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<char, String>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let raw: std::collections::HashMap<String, String> = serde_json::from_str(include_str!("../name-fold.json")).expect("name-fold.json 读得了");
        raw.into_iter().filter_map(|(k, v)| k.chars().next().map(|c| (c, v))).collect()
    })
}

/// 牌名 → 脚本文件名：小写，空格与连字符变下划线，其余标点去掉。
pub fn script_stem(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else if (ch == ' ' || ch == '-') && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::{script_stem, CardDb};

    #[test]
    fn names_differing_only_in_diacritics_or_punctuation_resolve() {
        let mut db = CardDb::from_texts([
            "Name:Aether Vial\nManaCost:1\nTypes:Artifact\n",
            "Name:Lim-Dûl's Vault\nManaCost:U B\nTypes:Artifact\n",
            "Name:Jötun Grunt\nManaCost:1 W\nTypes:Creature Giant Soldier\nPT:4/4\n",
        ]);
        for (written, official) in [
            ("Æther Vial", "Aether Vial"),
            ("AEther Vial", "Aether Vial"),
            ("Lim-Dûl’s Vault", "Lim-Dûl's Vault"),
            ("Lim-Dul's Vault", "Lim-Dûl's Vault"),
            ("jötun grunt", "Jötun Grunt"),
            ("Jotun Grunt", "Jötun Grunt"),
        ] {
            assert_eq!(db.get(written).map(|d| d.name.clone()), Ok(official.to_string()), "{written}");
            assert_eq!(db.official_name(written), official, "{written}");
        }
        assert_eq!(db.official_name("Aether Vial"), "Aether Vial");
        assert!(db.get("Aether Vials").is_err());
    }

    #[test]
    fn folded_collisions_are_not_guessed() {
        let mut db = CardDb::from_texts(["Name:Ab-C\nManaCost:1\nTypes:Artifact\n", "Name:Abc\nManaCost:1\nTypes:Artifact\n"]);
        assert!(db.get("Ab-C").is_ok() && db.get("Abc").is_ok());
        assert!(db.get("AB C").is_err());
    }

    #[test]
    fn stems() {
        assert_eq!(script_stem("Lightning Bolt"), "lightning_bolt");
        assert_eq!(script_stem("Will-o'-the-Wisp"), "will_o_the_wisp");
        assert_eq!(script_stem("Ach! Hans, Run!"), "ach_hans_run");
    }
}
