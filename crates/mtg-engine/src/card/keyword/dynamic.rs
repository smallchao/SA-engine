//! 值到用时才定的关键字：数量是变量的（歼灭者 X、武士道 X）、按来源选的类别（所选类别地行）、
//! 按颜色或法术力值算的保护。编译成 [`Keyword::Dyn`]，
//! 持续效果套到第 6 层（或增益结算）时才落成普通关键字，规则层见 crate::keywords::dynamic。
//!
//! 另有一类只在「去掉」「共有」里出现的关键字族（[`Keyword::Family`]）：「失去保护」去掉所有保护，
//! 「共有地行」拿到所有地行（共有关键字本身是 card/statics/layer_mods.rs 的 SharedKeywords）。族不能直接被获得。

use serde::Serialize;

use crate::card::ability::Amount;
use crate::card::filter::valid::ValidExpr;
use crate::card::keyword::Keyword;
use crate::card::Unsupported;

/// 关键字族：一个词代表某关键字的全部实例。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KwFamily {
    Landwalk,
    /// 所有保护
    Protection,
    /// 只算反色保护（「任一颜色的保护」）
    ProtectionColor,
    /// 所有「与……结队」
    BandsWithOther,
    Ward,
}

impl KwFamily {
    pub fn parse(s: &str) -> Option<KwFamily> {
        Some(match s.trim() {
            "Landwalk" => KwFamily::Landwalk,
            "Protection" => KwFamily::Protection,
            "ProtectionColor" => KwFamily::ProtectionColor,
            "Bands with other" => KwFamily::BandsWithOther,
            "Ward" => KwFamily::Ward,
            _ => return None,
        })
    }

    pub fn matches(&self, k: &Keyword) -> bool {
        match self {
            KwFamily::Landwalk => matches!(k, Keyword::Landwalk(_) | Keyword::LandwalkValid(_)),
            KwFamily::Protection => matches!(k, Keyword::Protection(_) | Keyword::ProtectionFrom(..)),
            KwFamily::ProtectionColor => matches!(k, Keyword::Protection(_)),
            KwFamily::BandsWithOther => matches!(k, Keyword::BandsWithOther(_)),
            KwFamily::Ward => matches!(k, Keyword::Ward(_) | Keyword::WardEither(..)),
        }
    }
}

/// 到用时才定的关键字。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum DynKw {
    Annihilator(Amount),
    Bushido(Amount),
    /// 结界守护 {X}，X 用时才算（Minthara, Merciless Soul：等于你的经验指示物数）
    Ward(Amount),
    /// 来源选的地类别的地行
    LandwalkChosen,
    /// 来源选的地类别的雪境地行（「所选类别的雪境地」）
    LandwalkChosenSnow,
    /// 来自来源选的颜色的辟邪
    HexproofChosenColor,
    /// 来自来源选的牌类别的保护
    ProtectionChosenType,
    /// 来自它自己颜色的保护
    ProtectionOwnColors,
    /// 来自你操控的永久物的颜色的保护
    ProtectionColorsYouCtrl,
    /// 来自你指挥官颜色标识以外每种颜色的保护
    ProtectionNotCommanderColors,
    /// 来自这些永久物里每个法术力值的保护
    ProtectionEachCmc(ValidExpr),
    /// 来自来源说出的牌名的保护（Runed Halo）
    ProtectionChosenName,
}

/// `K:` 行、赋予的关键字里认得的「用时才定」写法。不是返回 None。
pub(crate) fn parse(name: &str, rest: &[&str]) -> Option<Keyword> {
    let var = |n: &str| if n.trim().parse::<u32>().is_ok() { None } else { crate::card::filter::props::var_amount(n) };
    let d = match (name, rest) {
        ("Annihilator", [n]) => DynKw::Annihilator(var(n)?),
        ("Bushido", [n]) => DynKw::Bushido(var(n)?),
        // `Ward:X`：X 是这张牌的 SVar（费用写法如 `2`、`PayLife<…>` 不是 SVar，照常当费用读）
        ("Ward", [n]) => DynKw::Ward(var(n)?),
        ("Landwalk", ["ChosenType"]) => DynKw::LandwalkChosen,
        ("Landwalk", ["ChosenType.Snow", ..]) => DynKw::LandwalkChosenSnow,
        ("Hexproof", ["ChosenColor", ..]) => DynKw::HexproofChosenColor,
        ("Protection", ["ChosenType", ..]) => DynKw::ProtectionChosenType,
        ("Protection from cardColors", []) => DynKw::ProtectionOwnColors,
        ("Protection from colorsYouCtrl", []) => DynKw::ProtectionColorsYouCtrl,
        ("Protection from NotCommanderColorID", []) => DynKw::ProtectionNotCommanderColors,
        ("Protection", ["ChosenName"]) => DynKw::ProtectionChosenName,
        _ => return None,
    };
    Some(Keyword::Dyn(Box::new(d)))
}

/// 一串「共有」的关键字：普通关键字照常读，族另记。
pub fn parse_shared_list(list: &str) -> Result<Vec<Keyword>, Unsupported> {
    list.split('&')
        .map(|k| match KwFamily::parse(k) {
            Some(f) => Ok(Keyword::Family(f)),
            None => Keyword::parse_granted(k.trim()),
        })
        .collect()
}

/// 「失去……」里的一个词：族或普通关键字。
pub fn parse_removed(k: &str) -> Result<Keyword, Unsupported> {
    match KwFamily::parse(k) {
        Some(f) => Ok(Keyword::Family(f)),
        // 去掉什么都行（不用在战场上起作用）
        None => Keyword::parse(k.trim()),
    }
}

/// 持续效果 `AddKeyword$ Protection from EachCMCAmongDefined | KeywordDefined$ …`：落成一个用时才定的关键字；
/// `CalcKeywordN$` 把数量改写回 `AddKeyword$` 交给一般读法。共有关键字（`SharedKeywordsZone$`）归 card/statics/layer_mods.rs。
/// 不是这种写法返回 None。
pub fn take_static(p: &mut crate::card::script::Params) -> Result<Option<Keyword>, Unsupported> {
    // `AddKeyword$ Soulshift:N | CalcKeywordN$ X`：数量写成这张牌的 SVar，交回一般读法
    if let Some(n) = p.take("CalcKeywordN") {
        let k = p.take("AddKeyword").ok_or_else(|| Unsupported("CalcKeywordN 缺 AddKeyword".into()))?;
        p.map_insert("AddKeyword", &k.replace(":N", &format!(":{n}")));
    }

    if p.peek("AddKeyword") == Some("Protection from EachCMCAmongDefined") {
        p.take("AddKeyword");
        let v = p.take("KeywordDefined").ok_or_else(|| Unsupported("EachCMCAmongDefined 缺 KeywordDefined".into()))?;
        return Ok(Some(Keyword::Dyn(Box::new(DynKw::ProtectionEachCmc(ValidExpr::parse(&v)?)))));
    }
    Ok(None)
}
