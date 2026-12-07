//! 脚本行的长尾：`CopyFaceFrom:牌名`，这一面照抄另一张牌（预备牌的咒语面）。
//! 编译层不读文件：另一张牌的原文由卡牌库挂上来的「牌名 → 原文」来源给（见 CardDb）。没挂来源就不认。

use std::cell::RefCell;
use std::rc::Rc;

use crate::card::Unsupported;

type Source = Rc<dyn Fn(&str) -> Option<String>>;

thread_local! {
    static FACE_SOURCE: RefCell<Option<Source>> = const { RefCell::new(None) };
}

/// 卡牌库建起来时挂上「牌名 → 脚本原文」的来源。
pub fn set_face_source(f: impl Fn(&str) -> Option<String> + 'static) {
    FACE_SOURCE.with(|s| *s.borrow_mut() = Some(Rc::new(f)));
}

/// 一面的原文若是 `CopyFaceFrom:牌名`，换成那张牌（正面）的原文；不是这种写法原样返回。
pub fn resolve_copied_face(face: &str) -> Result<String, Unsupported> {
    let lines: Vec<&str> = face.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let Some(name) = lines.iter().find_map(|l| l.strip_prefix("CopyFaceFrom:")) else { return Ok(face.to_string()) };
    if lines.len() != 1 {
        return Err(Unsupported("CopyFaceFrom 旁边还有别的行".into()));
    }
    let name = name.trim();
    let src = FACE_SOURCE.with(|s| s.borrow().clone()).ok_or_else(|| Unsupported("脚本行 CopyFaceFrom".into()))?;
    let text = src(name).ok_or_else(|| Unsupported(format!("CopyFaceFrom 找不到 {name}")))?;
    // 照抄的是那张牌里名字对得上的那一面（分割牌、双面牌的一半）；名字对不上时取第一面，它自己就得是单面牌
    let sections: Vec<&str> = text.split("\nALTERNATE").collect();
    let named = sections.iter().position(|s| s.lines().any(|l| l.trim().strip_prefix("Name:").is_some_and(|n| n.trim() == name)));
    let section = sections[named.unwrap_or(0)];
    let mut out = String::new();
    for line in section.lines() {
        let t = line.trim();
        if t.starts_with("CopyFaceFrom:") || (t.starts_with("AlternateMode:") && named.is_none()) {
            return Err(Unsupported(format!("CopyFaceFrom 抄的 {name} 也是多面牌")));
        }
        if t.starts_with("AlternateMode:") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}
