# 專案關聯圖

由 `node tip/graph.js` 產生，不要手改。可以點的圖用瀏覽器開 [graph.html](graph.html)，資料在 [graph.json](graph.json)。格式參考 [graphify](https://github.com/Graphify-Labs/graphify)。

- 61 個程式檔、1589 個函式、97 個型別、66 節文件。測試不算。
- 4,795 條找到的關係（程式或文件裡真的寫著），477 條推測的（用名字或用字猜的，可能錯）。

## 大家都靠它

改這些檔最容易影響別的地方。

| 檔案 | 連到幾個檔 | 做什麼 |
|---|--:|---|
| `act` | 43 | 把動作做出來：走路、挖、往下挖、墊高、封住頭頂、打怪、合成、做裝備、放東西、燒、打動物 |
| `see` | 42 | 把真的方塊分成迷你世界的種類 |
| `build` | 34 | 量地、整地、照設計圖蓋、驗收 |
| `play` | 32 | 讓 AI 玩一場，每一步印「任務：動作」 |
| `trial` | 32 | 在本機測試伺服器上自己試 22 項 |
| `go` | 24 | 走到指定的座標、游泳、掉進水裡游上岸 |
| `menu` | 24 | 讀伺服器外掛的選單，筆記在 classes.md |
| `home` | 24 | 蓋家、修家、放東西進箱子 |

| 函式 | 幾個檔在用 | 做什麼 |
|---|--:|---|
| `see::block_at` | 39 | 腳站在哪一格。站在半磚或農地上時高度有小數，加 0.5 才不會算到地板裡 |
| `act::count` | 29 | 背包裡有幾個 |
| `act::block` | 24 | （沒寫說明） |
| `act::halt` | 21 | 還在動就回到 me 的正中央停好 |
| `act::break_block` | 19 | 挖掉一個方塊 |
| `trial::save` | 17 | 存 runs/ 裡的紀錄。測試的時候不存，免得弄髒真伺服器的。 |
| `act::face` | 15 | （沒寫說明） |
| `act::aim` | 14 | 從現在的位置看得到那個方塊的哪一點，太遠或被擋住就沒有。top 是一定要點在頂面 |
| `build::door` | 14 | 主屋蓋好了的話，大門在哪裡 |
| `boxes::holds` | 13 | 照上次的紀錄，箱子裡有幾個這種東西 |
| `see::solid` | 12 | 真的方塊算迷你世界的哪一種，身體可以穿過去就是 None。找路一次要問幾百萬遍，所以先全部算好 |
| `menu::title` | 12 | 外掛給的東西叫什麼，普通的東西沒有 |

## 分成幾群

呼叫越多的檔案越會分在同一群，群名是裡面連最多的三個檔。

- **play、world、task**：`play`、`world`、`task`、`ppo`、`rng`、`net`、`gpu/src/main.rs`、`life`、`src/main.rs`、`video`、`pace`
- **manor、boxes、menu**：`manor`、`boxes`、`menu`、`mood`、`coin`、`stock`、`smith`、`talk`、`points`、`words`
- **trial、hell、blaze**：`trial`、`hell`、`blaze`、`end`、`trek`、`dragon`、`potion`、`will`、`bow`
- **act、home、brawl**：`act`、`home`、`brawl`、`soil`、`enchant`、`fell`、`grove`、`grave`
- **nether、go、dig**：`nether`、`go`、`dig`、`magic`、`hunt`、`reclaim`、`swim`
- **see、farm、ranch**：`see`、`farm`、`ranch`、`light`、`forage`、`fish`
- **web、trace、main**：`web`、`trace`、`main`、`again`、`pack`
- **build、claim、estate**：`build`、`claim`、`estate`
- **單獨的檔案**：`lib`、`scenes`

## 想不到的關係

這兩個檔不同群，中間只有這一條。

- `brawl::track` → `words::beast`：怪物的中文名字，不認得就說「那個東西」
- `fell::seedlings` → `smith::hungry`：有金子卻沒蘋果，砍橡樹的時候多打一點樹葉
- `play::game` → `forage::step`：附近有缺的就去拿一次。回傳有沒有做，做了的話人會移動
- `web::now` → `reclaim::left`：地面上和地底各還有幾個沒收回來
- `play::levels` → `points::spend`：有點數就花掉。回傳點了哪些
- `manor::settle` → `soil::haul`：出門挖土，再傳送回家。hole 是還有幾格要填。要在家裡叫，回來時也在家裡
- `soil::dig` → `build::empire`：這一格在帝國裡面，或離帝國不到 by 格嗎。連還沒蓋的地方也算
- `potion::visit` → `farm::bottle`：去湖邊把 n 個玻璃瓶裝滿水

## 互相呼叫的檔案

兩邊都用到對方，改一邊要看另一邊。連最多的六對，一共 59 對。

- `act` 和 `see`：64 條
- `act` 和 `build`：54 條
- `go` 和 `see`：51 條
- `farm` 和 `see`：50 條
- `act` 和 `nether`：39 條
- `build` 和 `manor`：37 條

## 規則和程式的對應（推測）

看 `tip/rules.md` 的每一節和哪些檔的說明用字最像。

- 每一步的順序：`play`
- 保命：`magic`、`brawl`、`act`
- 裝備：`act`
- 火把和木炭：`light`
- 練等級：`points`
- 地底狩獵點：`hunt`
- 養動物：`ranch`
- 進地獄的準備：`nether`、`dig`
- 地獄和終界：`blaze`、`hell`
- 種田：`farm`
- 帝國：`build`、`coin`、`act`
- OS 和心情：`mood`、`talk`
- 還做不到的事：`pack`

## 可以問的問題

1. 為什麼 `act` 連到 43 個檔？要不要拆開？
2. `act` 和 `see` 互相呼叫，能不能只留一個方向？
3. `brawl::track` 為什麼要用 `words::beast`？
4. `play::game`、`act::block`、`menu::look` 很多地方在用，但沒寫說明，它們做什麼？
5. 有 140 個函式找不到誰在用（可能是函式庫呼叫的，或用我認不出的寫法），像 `life::Yard::left_blocks`、`life::Yard::best`、`life::Yard::danger`，還需要嗎？
6. `again`、`bow`、`boxes`、`claim`、`dragon` 對不到規則的哪一節，規則漏寫了嗎？
