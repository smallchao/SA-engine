//! 打包用：给卡牌目录生成随包的脚本索引（`<cardsfolder>-native-index.json`，写在目录旁）。
//! 装好后第一次开局直接读它，不用把 3.4 万个脚本现扫一遍（刚装的文件第一次读要过杀毒扫描，旧电脑上要好几分钟）。
//! 用法：card-index <cardsfolder 目录>

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("用法：card-index <cardsfolder 目录>");
        std::process::exit(2);
    };
    match mtg_engine::db::write_bundled_script_index(std::path::Path::new(&root)) {
        Ok((file, n)) => println!("{n} 个脚本 → {}", file.display()),
        Err(e) => {
            eprintln!("写不了随包索引：{e}");
            std::process::exit(1);
        }
    }
}
