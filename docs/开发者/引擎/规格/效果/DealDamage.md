---
id: 效果/DealDamage
综合规则: [120, 510, 609.7]
状态: 草稿
覆盖牌数: 2889
---

# 造成伤害（DealDamage）

来源对一个或多个牌手、生物、鹏洛客、战役造成指定数量的伤害。**示例规格，只写了最常用的参数，其余待补。**

## 行为

1. 施放或起动时：按 `ValidTgts$` 选目标（数量由 `TargetMin$`/`TargetMax$` 定，缺省恰好 1 个）。
   有 `DividedAsYouChoose$` 时，此时就要分配伤害（综合规则 601.2d），每个目标至少 1 点。
2. 结算时：先复查目标合法性；全部不合法则整个咒语或异能不结算（608.2b），部分不合法则只对合法的造成伤害。
3. 伤害量取 `NumDmg$`，可以是数字或变量名；在结算时取值。
4. 伤害来源：缺省是这张牌本身，`DamageSource$` 可以换成别的对象；来源已离场时用它最后的已知信息（609.7）。
5. 伤害按 120.3 生效：对牌手失去生命（感染则得中毒指示物）、对鹏洛客移去忠诚指示物、对生物记伤害（凋零/感染则放 -1/-1 指示物）；
   系命让来源操控者得等量生命；死触让受伤生物在下一次状态动作检查时被消灭。
6. 伤害为 0 或被防止则不算造成伤害，不产生「造成伤害」事件。
7. 每一处实际造成的伤害产生一个事件（来源、受伤者、数量、是否战斗伤害），供触发使用。

## 脚本参数

| 参数 | 含义 | 缺省 |
|---|---|---|
| `NumDmg$` | 伤害量，数字或变量 | 必填 |
| `ValidTgts$` | 目标的合法范围（`Any` = 任意目标：生物、牌手、鹏洛客、战役） | 无则不取目标 |
| `Defined$` | 不取目标时的受伤者（如 `You`、`Opponent`、`Self`） | — |
| `TargetMin$` / `TargetMax$` | 目标数量上下限 | 1 / 1 |
| `DividedAsYouChoose$` | 伤害总量在目标间自由分配 | 否 |
| `DamageSource$` | 改用别的对象当伤害来源 | 本牌 |
| `TgtPrompt$`、`SpellDescription$`、`StackDescription$` | 提示与描述文字，不影响规则 | — |

## 边界情况

1. 目标生物在结算前变得不合法（辟邪、离场）：不造成伤害，咒语照常进坟场。
2. 分配伤害的多个目标里一部分不合法：合法的那部分仍按原分配数受伤，不重新分配。
3. 伤害被防止一部分：只对剩余部分适用系命、死触、感染。
4. 伤害让牌手生命降到 0：牌手在下一次状态动作检查时输，不是立刻输。

## 与 Forge 的有意偏差

无（待核对）。

## 场景

```forge-script
A:SP$ DealDamage | ValidTgts$ Any | NumDmg$ 3 | SpellDescription$ CARDNAME deals 3 damage to any target.
```

```json
{
  "name": "闪电击打脸",
  "players": [
    { "life": 20, "hand": ["Lightning Bolt"], "battlefield": ["Mountain"], "library": ["Plains"] },
    { "life": 20, "library": ["Forest"] }
  ],
  "start": { "turn": 1, "active": 0, "phase": "main1" },
  "actions": [
    { "seat": 0, "cast": "Lightning Bolt", "targets": [{ "player": 1 }], "pay": "auto" },
    { "passUntil": "stackEmpty" }
  ],
  "expect": [
    { "player": 1, "life": 17 },
    { "seat": 0, "zone": "graveyard", "contains": ["Lightning Bolt"] }
  ]
}
```

```json
{
  "name": "闪电击杀熊",
  "players": [
    { "life": 20, "hand": ["Lightning Bolt"], "battlefield": ["Mountain"], "library": ["Plains"] },
    { "life": 20, "battlefield": ["Grizzly Bears"], "library": ["Forest"] }
  ],
  "start": { "turn": 1, "active": 0, "phase": "main1" },
  "actions": [
    { "seat": 0, "cast": "Lightning Bolt", "targets": [{ "card": "Grizzly Bears", "seat": 1 }], "pay": "auto" },
    { "passUntil": "stackEmpty" }
  ],
  "expect": [
    { "seat": 1, "zone": "graveyard", "contains": ["Grizzly Bears"] },
    { "player": 1, "life": 20 }
  ]
}
```
