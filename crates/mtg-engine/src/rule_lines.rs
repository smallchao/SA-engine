//! 牌脚本的异能描述（`SpellDescription$`／`TriggerDescription$`）对得上 Oracle 的第几行。
//! 对局里拿它给起动菜单、堆叠叙述配中文（mtg-engine-sidecar 的 stack_text），DIY 编辑器拿它当场指出哪一行对不上
//! （桌面端 cards/diy_editor）：两处同一份比对规则。

/// 去掉标点、大小写，CARDNAME 换成牌名。
pub fn norm(s: &str, name: &str) -> String {
    let s = s.replace("CARDNAME", name).replace("NICKNAME", name.split(',').next().unwrap_or(name));
    let s: String = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '{' || c == '}' { c } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 描述对得上的 Oracle 行：一样，或者一句包含另一句（短的那句也得够长），否则取词重合最多、过六成的。
pub fn align(oracle: &[String], desc: &str, name: &str) -> Option<usize> {
    align_as_written(oracle, desc, name).or_else(|| {
        // 脚本描述带提示括号、Oracle 那行不带（「Surveil 1. (Look at the top card…)」对「[-1]: Surveil 1.」），或者反过来：去掉括号再对
        let bare: Vec<String> = oracle.iter().map(|l| without_reminder(l)).collect();
        let d = without_reminder(desc);
        (d != desc || bare.as_slice() != oracle).then(|| align_as_written(&bare, &d, name)).flatten()
    })
}

/// 去掉圆括号里的提示文字。
pub fn without_reminder(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '(' | '（' => depth += 1,
            ')' | '）' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn align_as_written(oracle: &[String], desc: &str, name: &str) -> Option<usize> {
    let d = norm(desc, name);
    if d.is_empty() {
        return None;
    }
    let lines: Vec<String> = oracle.iter().map(|l| norm(l, name)).collect();
    if let Some(i) = lines.iter().position(|l| *l == d) {
        return Some(i);
    }
    // 起动式异能的描述常只写效果（「Scry 2.」），Oracle 那行前面多了费用（「1, {T}: Scry 2.」）：冒号后的效果一样也算。
    // 先于「互相包含」判：「Tap target creature.」也被「Untap target creature.」包含，后判就对到重置那一行（支配法杖）
    let effect = |l: &str| l.split_once(['：', ':']).map(|(_, e)| norm(e, name));
    if let Some(i) = oracle.iter().position(|l| effect(l).as_deref() == Some(d.as_str())) {
        return Some(i);
    }
    // 按整词包含（两头补空格再比）：「tap target creature」不算在「untap target creature」里
    let words = |s: &str| format!(" {s} ");
    if let Some(i) = lines.iter().position(|l| (l.len() >= 12 && words(&d).contains(&words(l))) || (d.len() >= 12 && words(l).contains(&words(&d)))) {
        return Some(i);
    }
    // 费用里也带冒号的（进展天际「{1}, {T}: Sacrifice Horizon of Progress: Draw a card.」）：按最后一个冒号再对一次
    let last = |l: &str| l.rsplit_once(['：', ':']).map(|(_, e)| norm(e, name));
    if let Some(i) = oracle.iter().position(|l| last(l).as_deref() == Some(d.as_str())) {
        return Some(i);
    }
    let words: Vec<&str> = d.split(' ').collect();
    let (best, score) = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let lw: Vec<&str> = l.split(' ').collect();
            let hit = words.iter().filter(|w| lw.contains(w)).count();
            (i, hit as f64 / words.len().max(lw.len()) as f64)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    (score >= 0.6).then_some(best)
}

