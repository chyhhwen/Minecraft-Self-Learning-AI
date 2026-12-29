//! 死掉以後：記下來，下次回到家先去把墓碑裡的東西拿回來。死過的話，加蓋的時候會先要燈、籬笆和城牆
use crate::{act::Try, home, menu};
use azalea::prelude::*;

/// 死過幾次、還有幾個墓碑沒拿、這個墓碑試過幾次
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../runs/graves.txt");
/// 同一個墓碑最多試幾次，和一趟回家最多試幾次
const TRIES: (u32, u32) = (8, 3);
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Graves { died: u32, owed: u32, tries: u32 }
impl Graves {
    fn parse(s: &str) -> Graves { let n: Vec<u32> = s.split_whitespace().filter_map(|n| n.parse().ok()).collect(); match n[..] { [died, owed, tries] => Graves { died, owed, tries }, _ => Graves::default() } }
    fn load() -> Graves { Graves::parse(&std::fs::read_to_string(FILE).unwrap_or_default()) }
    fn save(self) { if let Err(e) = crate::trial::save(FILE, format!("{} {} {}\n", self.died, self.owed, self.tries)) { println!("        墓碑記不下來：{e}"); } }
    fn die(self) -> Graves { Graves { died: self.died + 1, owed: self.owed + 1, tries: 0 } }
    /// 去拿了一次。got 是拿到了，沒有墓碑是 None
    fn tried(self, got: Option<bool>) -> Graves {
        match got {
            None => Graves { owed: 0, tries: 0, ..self },
            Some(true) => Graves { owed: self.owed.saturating_sub(1), tries: 0, ..self },
            // 一直拿不到就算了，不要每次回家都去送死
            Some(false) if self.tries + 1 >= TRIES.0 => Graves { owed: self.owed.saturating_sub(1), tries: 0, ..self },
            Some(false) => Graves { tries: self.tries + 1, ..self },
        }
    }
}

/// 剛死掉
pub fn note() { Graves::load().die().save(); }
/// 以前死過嗎
pub fn died() -> bool { Graves::load().died > 0 }

/// 站在家裡：還有墓碑沒拿就去拿。旁邊有危險就等 15 秒再試，還是不行就下次回家再說
pub async fn collect(bot: &Client) -> Try {
    for n in 0..TRIES.1 {
        let g = Graves::load();
        if g.owed == 0 { return Ok(()); }
        if bot.health()? < *crate::MOST.lock().unwrap() * 0.7 { crate::act::mend(bot).await?; }
        println!("        去墓碑拿東西，還有 {} 個", g.owed);
        let did = menu::loot(bot, 0).await;
        if let Ok(o) = bot.get_container() && o.id() != 0 { o.send_close(); bot.wait_ticks(10).await; }
        // 不管怎樣，人要先回到家
        if !home::warp(bot).await? { return Err("從墓碑回不了家".into()); }
        // 裝不下的還在墓碑裡：護甲穿上、多的放箱子，再去一次，不算失敗
        if did.as_ref().is_err_and(|e| e.to_string() == menu::MORE) {
            println!("        {}，先放好再去一次", menu::MORE);
            crate::act::wear(bot, crate::see::block_at(bot.position()?)).await?;
            // store 會留蓋房子要的木頭和木板，騰不出位置，真的發生過：連去 4 次都還是滿的
            crate::boxes::lighten(bot, &crate::build::boxes(bot)?.unwrap_or_default()).await?;
            continue;
        }
        let got = match &did { Ok(()) => Some(true), Err(e) if e.to_string() == menu::EMPTY => None, Err(_) => Some(false) };
        let now = g.tried(got);
        now.save();
        match did {
            Ok(()) => println!("        墓碑裡的東西拿回來了"),
            Err(e) => { println!("        {e}"); if now.owed < g.owed { println!("        試了 {} 次，不拿了", TRIES.0); } else if n + 1 < TRIES.1 && got.is_some() { bot.wait_ticks(300).await; } }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_what_is_left_in_the_graves() {
        let g = Graves::default().die().die();
        assert_eq!(g, Graves { died: 2, owed: 2, tries: 0 });
        assert_eq!(g.tried(Some(true)), Graves { died: 2, owed: 1, tries: 0 });
        assert_eq!(g.tried(None).owed, 0, "清單是空的就不用再去");
        let mut n = g;
        for _ in 0..TRIES.0 { n = n.tried(Some(false)); }
        assert_eq!(n, Graves { died: 2, owed: 1, tries: 0 }, "試太多次就放棄這一個");
        assert_eq!(Graves::parse("2 1 3\n"), Graves { died: 2, owed: 1, tries: 3 });
        assert_eq!(Graves::parse("壞掉"), Graves::default());
    }
}
