# mc-self-learn

AI 在迷你版 Minecraft 裡從零自己學生存，再進真的伺服器玩。訓練的部分是純 Rust，沒有外部套件。

- bot 會做什麼、不會做什麼：[rules.md](tip/rules.md)
- 進度和計畫：[plan.md](tip/plan.md)
- 每一版改了什麼：[versions.md](tip/versions.md)
- 伺服器的職業、技能、商店：[classes.md](tip/classes.md)

## 訓練

```bash
cargo test --release
cargo run --release -- train 40
cargo run --release -- eval 1000
cargo run --release -- replay 0
```

- `train`：後面是百萬步，從零重練。舊模型改名成 `runs/model.N.bin`。
- `eval`：在沒看過的世界測試，跟亂選比較。
- `replay`：後面是世界編號，產生 `runs/replay.html`；有裝 [ffmpeg](https://ffmpeg.org/) 就也做影片。

## bot

用 [Azalea](https://github.com/azalea-rs/azalea) 進真遊戲。第一次會自動裝 nightly 並編譯。

```powershell
powershell -ExecutionPolicy Bypass -File bot/server.ps1   # 本機測試伺服器，打 stop 關掉
cd bot
cargo run --release                    # 只連進去看，印出座標、血量、背包
cargo run --release -- play            # 讓 AI 玩，後面加數字是玩幾小時
cargo run --release -- go 10 64 -20    # 走到座標就離線，go 換成 way 只印路線
cargo test --release                   # 不用連伺服器
```

- 連別台伺服器：設環境變數 `MC_SERVER`；要正版帳號再設 `MC_ACCOUNT`，第一次會印出微軟的登入連結。
- **換伺服器要先把 `runs/` 裡的 `.txt` 全部移走。** 裡面記的是這台伺服器的家、領地、田和箱子在哪裡，留著她會去挖那個位置。
- **不要在別人家附近開始。** 只用原木、石頭或土蓋的房子她認不出來，會挖掉。
- 她會往下挖很深，地上會留下洞和柱子。

### menu 指令

寫法是 `cargo run --release -- menu 要做的事`，可以接好幾個。她自己玩的時候大多會自己決定，這是不想等的時候用的。

| 指令 | 做什麼 |
|---|---|
| `visit` | 回家整理、蓋 5 分鐘 |
| `stone:200`、`slate:200` | 去地底挖鵝卵石、深板岩 |
| `hunt:10` | 地底狩獵 10 分鐘 |
| `raze visit` | 拆掉莊園、整平、重蓋。**拆了就回不去** |
| `whole:x,y,z,x,y,z` | 把全部的領地併成這兩個角中間的一塊，**會花金幣**，中途停了再下一次會接著做。附近有別的玩家會先等，認識的人寫進 `runs/friends.txt` 就不用等 |
| `rods:60`、`pearls:60`、`debris:20`、`loot:60` | 去地獄拿烈焰棒、珍珠、遠古遺骸、模板（未驗） |
| `end:90`、`dragon:120`、`wings:120` | 找終界傳送門、打終界龍、去終界城拿鞘翅（未驗） |
| `/指令 數字` | 開伺服器的選單再點第幾格，**可能會花錢**，見 [classes.md](tip/classes.md) |
| `ticket` | 前面的指令被說沒有權限的話，開工單請管理員開放。例如 `menu /trash ticket`。`ticket:test` 是開一張寫明是測試的 |
| `crate` | 走到領地裡的抽獎箱點一下，看伺服器怎麼說。身上有鑰匙就真的抽 |
| `trial`、`trial:5`、`trial:long` | 只在本機測試伺服器：自己試 30 項功能，結果在 `runs/trial.txt`。設了 `MC_ACCOUNT` 就不跑，才不會在真伺服器上試 |

## 看畫面

- **即時**：bot 開著時用瀏覽器開 <http://127.0.0.1:8264>。看得到四周、裝備、背包、OS、蓋到哪裡和還缺什麼、存了多少錢、開過的工單。只有這台電腦連得到，只能看。一打開只有遊戲畫面和下面正中間她的 OS；按 H，或動一下滑鼠按「顯示介面」，就看得到全部的資料，按「隱藏所有介面」或再按 H 收起來。
- **重播**：開 `docs/index.html`，或看 [GitHub Pages](https://chyhhwen.github.io/Minecraft-Self-Learning-AI/)。推上去網站才會更新。「每場重播」和「地獄追蹤」都有底圖，是從上面看下來的方塊：網站用代表色；想在自己的電腦看真的材質，跑一次 `node tip/tiles.js`（材質圖有版權，不進 git）。
- **程式關聯圖**：開 `tip/graph.html`，或重播網頁的「程式關聯圖」。重點在 [GRAPH_REPORT.md](tip/GRAPH_REPORT.md)，程式改了用 `node tip/graph.js` 更新。
- **迷你世界重播**：`runs/replay.html`。

## 檔案

- `src/world.rs`：AI 知道的事和看方塊的規則（`World`，bot 也用）、訓練用的世界、配方、獎勵（`Sim`）
- `src/task.rs`：任務怎麼拆成動作、保命規則、AI 選任務時知道什麼（bot 也用）
- `src/life.rs`：裝備齊了以後的事：AI 知道什麼（bot 也用）、她在意什麼、訓練用的家和外面
- `src/net.rs`：神經網路（正向、反向、存讀檔）
- `src/ppo.rs`：自己玩 → 訓練的迴圈、評估
- `src/rng.rs`：亂數，同一個種子一定得到同一個結果
- `src/replay.html`：重播頁面的樣板
- `src/video.rs`：把重播做成影片
- `src/lib.rs`：讓 `bot/` 共用上面這些
- `bot/src/main.rs`：連進真伺服器的 bot
- `bot/src/see.rs`：把真的方塊分成迷你世界的種類
- `bot/src/again.rs`：斷線後自己連回去
- `bot/src/pace.rs`：每種動作真的花多久，跟迷你世界比
- `bot/src/act.rs`：把動作做出來：走路、挖、往下挖、墊高、封住頭頂、打怪、合成、做裝備、放東西、燒、打動物
- `bot/src/play.rs`：讓 AI 玩一場，每一步印「任務：動作」
- `bot/src/nether.rs`：進地獄的準備，找岩漿、做工具、做黑曜石、點傳送門、著火自救
- `bot/src/hell.rs`：進出地獄，看一眼就回來，去之前收好東西
- `bot/src/soil.rs`：整地缺土時到外面挖土
- `bot/src/clay.rs`：到水邊挖黏土，回家燒紅磚
- `bot/src/will.rs`：自己決定要不要去地獄和終界，記下去過的結果
- `bot/src/trek.rs`：在地獄走路，避開岩漿、挖路、搭橋
- `bot/src/blaze.rs`：找地獄要塞、打或躲怪物、蓋掩體打烈焰人、拿烈焰棒，也用來找終界珍珠、開堡壘遺跡的箱子和逛終界要塞
- `bot/src/end.rs`：丟終界之眼找要塞，補滿傳送門，進終界看一眼或打龍
- `bot/src/dragon.rs`：打終界龍，射水晶、拆鐵欄杆、停下來的時候近身砍
- `bot/src/dig.rs`：從家旁邊往地底挖，找岩漿池，或挖蓋東西的石頭、金礦；在地獄挖遠古遺骸
- `bot/src/points.rs`：升級拿到的屬性點和技能點，自己點
- `bot/src/hunt.rs`：地底狩獵點，躲在石頭裡開一格窗用火球打怪
- `bot/src/reclaim.rs`：回收自己放的工作台和熔爐
- `bot/src/ranch.rs`：養動物，引進柵欄、餵食、養多了才吃
- `bot/src/farm.rs`：種小麥、胡蘿蔔、馬鈴薯，收成、做麵包
- `bot/src/bloom.rs`：多的種子做成骨粉，灑在自己的草地長花
- `bot/src/villager.rs`：跟路上的村民交易
- `bot/src/swim.rs`：趴平快泳
- `bot/src/menu.rs`：讀伺服器外掛的選單，筆記在 [classes.md](tip/classes.md)
- `bot/src/ticket.rs`：指令沒有權限就開工單，請管理員開放
- `bot/src/daily.rs`：在家領每日獎勵
- `bot/src/lucky.rs`：身上有抽獎鑰匙，就去抽自己領地裡的抽獎箱
- `bot/src/home.rs`：蓋家、修家、放東西進箱子
- `bot/src/grove.rs`：自己的橡樹園和甘蔗，自己種、自己收，水邊不夠就自己挖水坑
- `bot/src/fell.rs`：砍完整棵樹，高的墊上去砍
- `bot/src/magic.rs`：用技能模式放魔法打怪物
- `bot/src/estate.rs`：設計帝國的樣子和先後順序
- `bot/src/north.rs`：設計北邊外城，分成一小步一小步
- `bot/src/manor.rs`：回新家要做的事：看房子、備料、加蓋
- `bot/src/boxes.rs`：新家的分類箱，放東西和拿東西
- `bot/src/stock.rs`：配方表，算出要拿什麼、先做什麼、還缺什麼原料
- `bot/src/claim.rs`：自己畫領地，會花金幣
- `bot/src/deed.rs`：把全部的領地併成一個
- `bot/src/fish.rs`：釣魚，釣到的賣掉
- `bot/src/coin.rs`：賣石頭、魚、肉和多的農作物存金幣，用來買地和神話套裝
- `bot/src/build.rs`：量地、整地、照設計圖蓋、驗收
- `bot/src/loft.rs`：角樓的樓板和梯子，爬上去站在樓上蓋
- `bot/src/mood.rs`：把想法和心情寫進聊天室，什麼時候講
- `bot/src/words.rs`：她會講的句子，要加就加在這裡
- `bot/src/talk.rs`：跟玩家聊天，什麼時候講、跟誰講，遇到朋友蹲蹲
- `bot/src/gab.rs`：玩家說了什麼、要回什麼句子
- `bot/src/trial.rs`：在本機測試伺服器上自己試 30 項
- `bot/src/brawl.rs`：近身打架的腳步，和敢不敢打精英怪
- `bot/src/smith.rs`：金蘋果和獄髓裝，算還缺多少金子和遠古遺骸
- `bot/src/bow.rs`：射箭，算要抬多高、先瞄前面多少、會不會撞到東西
- `bot/src/potion.rs`：喝藥水、釀藥水
- `bot/src/feast.rs`：伺服器的四道料理，自己做，打硬的和挖石頭以前吃
- `bot/src/enchant.rs`：附魔，走進走出附魔區
- `bot/src/anvil.rs`：用鐵砧補鑽石裝、合附魔書
- `bot/src/bed.rs`：天黑躺一下
- `bot/src/wings.rs`：去終界城拿鞘翅，走遠路用飛的
- `bot/src/beacon.rs`：蓋烽火台
- `bot/src/forage.rs`：順路找花、甘蔗、羊毛這些材料
- `bot/src/grave.rs`：記下死過幾次，回家先拿墓碑
- `bot/src/light.rs`：地底太黑就插火把
- `bot/src/go.rs`：走到指定的座標、游泳、掉進水裡游上岸
- `bot/src/scenes.rs`：檢查轉換用的 10 種場景
- `bot/src/web.rs`：把 bot 的狀態和四周的方塊送給瀏覽器
- `bot/src/view.html`：看畫面的網頁，改了重新整理就看得到，不用重新建置
- `bot/src/pack.rs`：下載伺服器的材質包給網頁用
- `bot/src/trace.rs`：記錄真伺服器的場次，做成重播
- `bot/src/chart.rs`：記錄重播的底圖，存在 `docs/map/`
- `docs/ground.js`：在重播裡畫底圖
- `tip/tiles.js`：產生底圖的顏色和材質
- `gpu/`：把訓練搬到顯示卡，還沒做完，見 [gpu/README.md](gpu/README.md)
- `docs/index.html`、`app.js`、`style.css`：真伺服器重播和地獄追蹤的網頁，用 React 寫，不用編譯；`docs/vendor/` 是 React 和 htm
- `docs/`：網頁和每一場的紀錄，會放上 GitHub Pages，不要放伺服器位址。`games/`、`list.js`、`gear.js` 是 bot 寫的，`progress.js` 是照 `plan.md` 產生的
- `docs/graph.js`、`docs/graph-data.js`：程式關聯圖的畫面和資料，資料由 `tip/graph.js` 產生
- `bot/server.ps1`：開本機測試伺服器

## 迷你世界的規則

- 一場 3 個遊戲日，世界 48×48 格，地面在高度 64 以上，往下到 -60。
- 獎勵：里程碑第一次達成 +1，血量每增減 1 點 ±0.1。裝備齊了以後另外算蓋房子、活著和探險。
- AI 選任務，程式拆成動作，做不了的任務會先遮掉。
- 改了任務、物品、里程碑或 AI 知道的事的數量，就要重練。

跟真的 Minecraft 的差別：

- 沒有洞穴和岩漿。裝備齊了以後的家、田和探險只算時間、材料和危險。
- 怪物只有殭屍、骷髏、苦力怕和一種精英怪，頻率和血量是估的。
- 動作時間、肚子餓、工具耐久、礦的深度照 Java 版。
