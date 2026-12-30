//! 伺服器的材質包：連線時伺服器會送下載的地方，這裡跟遊戲一樣自己下載，給即時畫面用。
use azalea::app::{App, Update};
use azalea::packet::game::ResourcePackEvent;
use azalea::ecs::prelude::*;
use std::{path::{Path, PathBuf}, process::Command, sync::Mutex};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/pack");
/// 伺服器這次要大家用的，後面的蓋過前面的
static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(vec![]);

pub fn plugin(app: &mut App) { app.add_systems(Update, listen); }

fn listen(mut asked: MessageReader<ResourcePackEvent>) {
    for e in asked.read() {
        let Some(to) = place(&e.hash) else { println!("        材質包沒有附檢查碼，不下載"); continue };
        let mut all = ASKED.lock().unwrap();
        all.retain(|p| *p != to); // 重連會再送一次，照最後送的順序疊
        all.push(to.clone());
        let (url, hash) = (e.url.clone(), e.hash.clone());
        // 下載要好幾秒，不能擋住她
        std::thread::spawn(move || if !to.exists() { match fetch(&url, &hash, &to) {
            Ok(()) => println!("        材質包下載好了：{} KB", to.metadata().map_or(0, |m| m.len() / 1024)),
            Err(e) => println!("        材質包沒下載成：{e}"),
        } });
    }
}
/// 存在哪裡。檢查碼是伺服器給的，要真的是 SHA-1 才拿來當檔名
fn place(hash: &str) -> Option<PathBuf> {
    (hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Path::new(DIR).join(hash.to_lowercase() + ".zip"))
}
/// 下載到旁邊，檢查碼對了才放進去
fn fetch(url: &str, hash: &str, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(DIR).map_err(|e| e.to_string())?;
    let part = to.with_extension("part");
    let ok = Command::new("curl.exe").args(["-sSfL", "--proto", "=http,https", "--proto-redir", "=http,https", "-m", "300", "--max-filesize", "262144000", "-o"]).arg(&part).arg("--url").arg(url).status();
    if !ok.map_err(|e| e.to_string())?.success() { return Err("連不上或檔案太大".into()); }
    let sum = Command::new("certutil.exe").args(["-hashfile"]).arg(&part).arg("SHA1").output().map_err(|e| e.to_string())?;
    if !String::from_utf8_lossy(&sum.stdout).lines().any(|l| l.trim().replace(' ', "").eq_ignore_ascii_case(hash)) { let _ = std::fs::remove_file(&part); return Err("檢查碼不對".into()); }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}
/// 給網頁用的第 n 份，0 是最上面那份。伺服器會送好幾份，跟遊戲一樣全部疊起來。一份都還沒有就用你的 Minecraft 下載過最新的
pub fn layer(n: usize) -> Option<Vec<u8>> {
    let zip = |f: &Path| std::fs::read(f).ok().filter(|b| b.starts_with(b"PK"));
    let asked = ASKED.lock().unwrap().clone();
    let asked: Vec<_> = asked.iter().rev().filter(|f| f.exists()).collect();
    if !asked.is_empty() { return zip(asked.get(n)?); }
    if n > 0 { return None; }
    let all = PathBuf::from(std::env::var_os("APPDATA")?).join(".minecraft/downloads");
    let files = std::fs::read_dir(all).ok()?.flatten().filter_map(|d| std::fs::read_dir(d.path()).ok()).flat_map(|d| d.flatten());
    let mut files: Vec<_> = files.filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
    files.sort();
    files.iter().rev().find_map(|f| zip(&f.1))
}

#[cfg(test)]
mod tests {
    /// 檢查碼會變成檔名，不能讓它跑到別的資料夾
    #[test]
    fn only_a_real_hash_is_a_name() {
        for bad in ["", "../../x", &"g".repeat(40), &"a".repeat(41)] { assert!(super::place(bad).is_none()); }
        assert!(super::place(&"A1".repeat(20)).unwrap().ends_with("a1".repeat(20) + ".zip"));
    }
}
