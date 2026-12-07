//! 测量模式的开关：环境变量第一次读、手动切换、关掉时是真时间。
//! 只有一个测试函数——测量模式是整个进程的，顺序要定死。

use std::time::Duration;

use mtg_meter::{bump, measurement, now, set_measurement, since, Work};

#[test]
fn environment_switch_then_manual_override_then_real_time() {
    // 第一次问的时候读环境变量（大小写不论的 true 也算开）
    std::env::set_var("MTG_AI_MEASURE", "TRUE");
    assert!(measurement());
    // 读过一次就记住了：之后改环境变量不影响
    std::env::set_var("MTG_AI_MEASURE", "0");
    assert!(measurement());

    set_measurement(false);
    assert!(!measurement());
    // 真时间：记多少工作都不推时钟，睡一觉才推
    let t = now();
    for _ in 0..10_000 {
        bump(Work::Fork);
    }
    let after_work = since(t);
    assert!(after_work < Duration::from_millis(600), "一万次 bump 折算 600ms，真时间下不该有这么久：{after_work:?}");
    std::thread::sleep(Duration::from_millis(15));
    assert!(since(t) >= Duration::from_millis(15));

    // 再打开：时钟起点是线程固定基点＋已做工作，刚才那一万次 Fork 已经算进去
    set_measurement(true);
    let virtual_now = now();
    let t2 = now();
    assert_eq!(virtual_now, t2, "没做事，虚拟时钟不动");
    bump(Work::Sba);
    assert_eq!(since(t2), Duration::from_micros(5));
}
