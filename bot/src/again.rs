//! 斷線後自己連回來。外面這層只負責把遊戲開起來、等它結束；斷線、卡住、出錯就等一下再開一次。
//! 正常結束（玩滿時間、死掉）照舊整個結束，讓外面的腳本決定。
//! 用兩個程式，不在同一個程式裡重連：很多東西只在開場時算一次，重開才乾淨。
//! 外面這層被關掉，裡面的也會跟著結束，不會留一個沒人管的在伺服器上
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// 用這個代碼結束，就是要再連一次
pub const AGAIN: i32 = 75;
const CHILD: &str = "MC_CHILD";
/// 玩超過這麼久才斷，就不算連續失敗
const FINE: u64 = 300;
/// 連續失敗幾次就放棄，交給外面的腳本慢慢等
const TRIES: u32 = 4;
/// 結束時要用的代碼
pub static CODE: AtomicI32 = AtomicI32::new(0);

/// 第 n 次連續失敗，等幾秒再連：10、20、40、80，伺服器重開一次夠用了。一直連會被當成攻擊
fn wait(n: u32) -> u64 { 10 << n }
/// 這種斷線值得再連嗎。同一個帳號在別處登入就是你自己要玩，不搶；被封鎖、不在白名單、版本不對，再連也沒用
pub fn worth(why: &str) -> bool {
    let why = why.to_lowercase();
    !["another location", "duplicate_login", "banned", "whitelist", "white-list", "outdated", "incompatible", "其他地方", "其他位置", "別處", "重複登入", "封鎖", "封禁", "白名單"].iter().any(|w| why.contains(w))
}
/// 連不上、卡住的時候要用的代碼：在玩的話再開一次，其他的就是失敗
pub fn failed() -> i32 { if crate::playing() { AGAIN } else { 1 } }
/// 這次是斷線以後重開的
fn back() -> bool { std::env::var(CHILD).is_ok_and(|n| n != "1") }
/// 斷線以後要連回去的時候，同一個帳號已經在線上，就是使用者自己在玩，等他下線再進去，不把他踢掉。
/// 只看得到伺服器公開的名單，沒列出來的就不知道
pub async fn yield_to(name: &str, addr: &azalea::protocol::address::ResolvedAddr) {
    if !back() { return; }
    let mut told = false;
    // 照查到的位址問，讓 Azalea 自己查會碰到不通的 IPv6
    let ask = async || azalea::ping::ping_server_with_connection(addr.server.clone(), azalea::protocol::connect::Connection::new(&addr.socket).await?).await;
    while let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(10), ask()).await {
        if !r.players.is_some_and(|p| p.sample.iter().any(|s| s.name.eq_ignore_ascii_case(name))) { return; }
        if !told { println!("你自己在線上，等你下線再進去"); told = true; }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}
/// 斷線了：值得再連就記下來，等一下整個程式用 AGAIN 結束
pub fn lost(why: &str) { if worth(why) { CODE.store(AGAIN, Relaxed); } else { println!("這種斷線不自己連回去"); } }

/// 一直開到不用再開。once 是開一次，回傳代碼和開了幾秒。一開始就連不上的不重試，多半是位址或登入的問題
fn keep(mut once: impl FnMut() -> (i32, u64), mut sleep: impl FnMut(u64)) -> i32 {
    let (mut fails, mut first) = (0, true);
    loop {
        let (code, secs) = once();
        if code != AGAIN { return code; }
        if first && secs < 60 { return 1; }
        first = false;
        if secs >= FINE { fails = 0; }
        if fails >= TRIES { println!("連續 {TRIES} 次都連不回去，不試了"); return 1; }
        let n = wait(fails);
        fails += 1;
        println!("{n} 秒後自己連回去（第 {fails} 次）");
        sleep(n);
    }
}
/// 是外面這層的話，在這裡等到結束，不會回來。裡面那層直接回來，繼續玩
pub fn watch() {
    if std::env::var_os(CHILD).is_some() {
        // 外面那層被關掉，這條管子就會斷
        std::thread::spawn(|| { let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink()); println!("外面那層關掉了，跟著結束"); std::process::exit(0); });
        return;
    }
    let Ok(me) = std::env::current_exe() else { return };
    let mut n = 0;
    let once = || {
        n += 1;
        let begin = Instant::now();
        let mut child = match Command::new(&me).args(std::env::args_os().skip(1)).env(CHILD, n.to_string()).stdin(Stdio::piped()).spawn() { Ok(c) => c, Err(e) => { println!("開不起來：{e}"); return (1, 0); } };
        let pipe = child.stdin.take(); // 要留著，放掉的話裡面那層會以為外面關了
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        drop(pipe);
        (code, begin.elapsed().as_secs())
    };
    std::process::exit(keep(once, |n| std::thread::sleep(Duration::from_secs(n))));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 照順序給結果，回傳最後的代碼和每次等了幾秒
    fn run(all: &[(i32, u64)]) -> (i32, Vec<u64>, usize) {
        let (mut n, mut slept) = (0, vec![]);
        let code = keep(|| { let r = all.get(n).copied().unwrap_or((AGAIN, 5)); n += 1; r }, |s| slept.push(s));
        (code, slept, n)
    }
    #[test]
    fn comes_back_only_when_it_should() {
        assert_eq!(run(&[(0, 4000)]), (0, vec![], 1), "玩滿時間就結束");
        assert_eq!(run(&[(AGAIN, 3)]), (1, vec![], 1), "一開始就連不上");
        assert_eq!(run(&[(AGAIN, 900), (AGAIN, 900), (0, 10)]), (0, vec![10, 10], 3), "每次都玩了一陣子才斷");
        assert_eq!(run(&[(AGAIN, 900), (AGAIN, 5), (AGAIN, 5), (0, 10)]).1, [10, 20, 40], "伺服器在重開，越等越久");
        let (code, slept, n) = run(&[(AGAIN, 900)]);
        assert_eq!((code, slept.len(), n), (1, TRIES as usize, TRIES as usize + 1), "一直連不回去就放棄");
        assert_eq!(slept, [10, 20, 40, 80]);
    }
    #[test]
    fn never_fights_the_owner_for_the_account() {
        for w in ["You logged in from another location", "multiplayer.disconnect.duplicate_login", "You are banned from this server.\nReason: …", "You are not white-listed on this server!", "你不在白名單"] { assert!(!worth(w), "{w}"); }
        for w in ["Timed out", "Server closed", "Internal Exception: java.io.IOException", "", "伺服器重新啟動中"] { assert!(worth(w), "{w}"); }
    }
}
