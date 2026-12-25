# mc-self-learn

AI 在迷你版 Minecraft 裡從零自己學生存。純 Rust，沒有外部套件。

## 指令

```bash
cargo test --release
cargo run --release -- train 15
cargo run --release -- eval 1000
cargo run --release -- replay 0
```

- `train`：後面是百萬步。會從零重練，舊模型改名成 `runs/model.N.bin`。
- `eval`：在訓練沒看過的世界測試，跟亂按比較。
- `replay`：後面是世界編號，產生 `runs/replay.html`，用瀏覽器開。

## bot

`bot/` 是進真遊戲的部分，用 [Azalea](https://github.com/azalea-rs/azalea)。平常只是連進伺服器站著，印出座標、血量、飽食、背包，還有四周 9×9 格；加上 `play` 才會讓 AI 玩一場。開兩個終端機，都在專案根目錄：

```powershell
powershell -ExecutionPolicy Bypass -File bot/server.ps1
```

```powershell
cd bot
cargo run --release
cargo run --release -- play
cargo run --release -- go 10 64 -20
```

- 第一個是本機測試伺服器，只有這台電腦連得到。第一次會先下載，同意 EULA 後再執行一次。打 `stop` 關掉。
- 第二個是 bot，三行選一行，按 Ctrl+C 結束。第一次會自動裝 nightly 並編譯，要等幾分鐘。
- `play` 用 `runs/model.bin` 的模型，從角色現在站的地方開始，死掉或做滿 1,500 步就離線。一步裡同一種東西多出超過 16 個（通常是別人給的）也會停下來離線。只在起點四周 48×48 格內活動。
- `go` 走到指定的座標就離線，被埋住會自己挖出來，泡在水裡會先游上岸。只挖起點附近的土、石頭和礦。把 `go` 換成 `way` 就只印路線。
- **起點四周 48×48 格內不要有房子。** 原木牆它會當成樹，石頭牆、土牆會直接挖掉。
- 它會往腳下挖很深去找石頭和礦，再用鵝卵石墊回來，地上會留下洞和石柱。
- 平坦世界的地底只有兩層土，沒有石頭可以挖，要自己擺，或換成一般生成的世界。
- bot 開著時，用瀏覽器開 <http://127.0.0.1:8264> 就能即時看它的畫面。只有這台電腦連得到，也只能看。方塊、生物、物品的樣子從你裝的 Minecraft 讀，沒裝的話方塊只有單色、生物只有名字。玩家的皮膚由瀏覽器跟 Mojang 的網站拿。
- 要連別台伺服器，先設環境變數 `MC_SERVER`。伺服器要正版帳號的話，再設 `MC_ACCOUNT`（名字隨便取），第一次會印出微軟的登入連結。
- 在 `bot/` 執行 `cargo test --release` 會檢查方塊有沒有轉對、走路會不會衝過頭，不用連伺服器。

## 檔案

- `src/world.rs`：AI 知道的事和看方塊的規則（`World`，bot 也用）、訓練用的世界、配方、獎勵（`Sim`）
- `src/task.rs`：任務怎麼拆成動作、AI 選任務時知道什麼（bot 也用）
- `src/net.rs`：神經網路（正向、反向、存讀檔）
- `src/ppo.rs`：自己玩 → 訓練的迴圈、評估
- `src/replay.html`：重播頁面的樣板
- `src/lib.rs`：讓 `bot/` 共用上面這些
- `bot/src/main.rs`：連進真伺服器的 bot
- `bot/src/see.rs`：把真的方塊分成迷你世界的種類
- `bot/src/act.rs`：把動作做出來：走路、挖、往下挖、墊高、合成、放東西、燒、打動物
- `bot/src/play.rs`：讓 AI 玩一場，每一步印「任務：動作」
- `bot/src/go.rs`：走到指定的座標、掉進水裡游上岸
- `bot/src/scenes.rs`：檢查轉換用的 10 種場景
- `bot/src/web.rs`：把 bot 的狀態和四周的方塊送給瀏覽器
- `bot/src/view.html`：看畫面的網頁
- `bot/server.ps1`：開本機測試伺服器

## 規則

- 獎勵只有兩種：里程碑第一次達成 +1；血量每增減 1 點 ±0.1。
- AI 選任務，程式把任務拆成動作。做不了的任務會先遮掉（等同棋類的合法走法），「亂按」那組是亂選任務。
- 改了任務、物品、里程碑或 AI 知道的事的數量，舊模型就不能用，要重練。

## 跟真的 Minecraft 的差別

沒有洞穴、岩漿、怪物、日夜；工具不會壞；挖一下就掉；燒製不用等。
世界是 48×48 格，地面在高度 64 以上，往下到 -60。礦的深度照 Java 版概算。
