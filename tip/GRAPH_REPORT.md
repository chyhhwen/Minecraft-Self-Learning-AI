# 專案關聯圖

由 `node tip/graph.js` 產生，不要手改。可以點的圖用瀏覽器開 [graph.html](graph.html)，資料在 [graph.json](graph.json)。格式參考 [graphify](https://github.com/Graphify-Labs/graphify)。

- 77 個程式檔、2003 個函式、114 個型別、109 節文件。測試不算。
- 6,161 條找到的關係（程式或文件裡真的寫著），519 條推測的（用名字或用字猜的，可能錯）。

## 大家都靠它

改這些檔最容易影響別的地方。

| 檔案 | 連到幾個檔 | 做什麼 |
|---|--:|---|
| `act` | 57 | 把動作做出來：走路、挖、往下挖、墊高、封住頭頂、打怪、合成、做裝備、放東西、燒、打動物 |
| `see` | 54 | 把真的方塊分成迷你世界的種類 |
| `build` | 45 | 量地、整地、照設計圖蓋、驗收 |
| `trial` | 40 | 在本機測試伺服器上自己試 30 項 |
| `play` | 39 | 讓 AI 玩一場，每一步印「任務：動作」 |
| `boxes` | 34 | 新家的分類箱，放東西和拿東西 |
| `go` | 32 | 走到指定的座標、游泳、掉進水裡游上岸 |
| `menu` | 31 | 讀伺服器外掛的選單，筆記在 classes.md |

| 函式 | 幾個檔在用 | 做什麼 |
|---|--:|---|
| `see::block_at` | 49 | 腳站在哪一格。站在半磚或農地上時高度有小數，加 0.5 才不會算到地板裡 |
| `act::count` | 36 | 背包裡有幾個 |
| `act::block` | 30 | （沒寫說明） |
| `act::halt` | 25 | 還在動就回到 me 的正中央停好 |
| `act::break_block` | 22 | 挖掉一個方塊 |
| `trial::save` | 21 | 存 runs/ 裡的紀錄。測試的時候不存，免得弄髒真伺服器的。 |
| `act::face` | 20 | （沒寫說明） |
| `act::room` | 19 | 背包還空幾格 |
| `act::aim` | 18 | 從現在的位置看得到那個方塊的哪一點，太遠或被擋住就沒有。top 是一定要點在頂面 |
| `see::solid` | 17 | 真的方塊算迷你世界的哪一種，身體可以穿過去就是 None。找路一次要問幾百萬遍，所以先全部算好 |
| `boxes::holds` | 17 | 照上次的紀錄，箱子裡有幾個這種東西 |
| `see::near` | 17 | 四周的生物和掉在地上的東西，近的排前面。 |

## 分成幾群

呼叫越多的檔案越會分在同一群，群名是裡面連最多的三個檔。

- **play、world、task**：`play`、`world`、`task`、`ppo`、`rng`、`net`、`gpu/src/main.rs`、`life`、`src/main.rs`、`video`、`pace`
- **manor、boxes、stock**：`manor`、`boxes`、`stock`、`potion`、`smith`、`bloom`、`enchant`、`feast`、`anvil`、`beacon`、`bed`
- **act、home、farm**：`act`、`home`、`farm`、`brawl`、`grove`、`clay`、`light`、`soil`、`fell`、`grave`
- **menu、coin、trace**：`menu`、`coin`、`trace`、`claim`、`lucky`、`ticket`、`deed`、`points`、`chart`、`daily`
- **trial、hell、blaze**：`trial`、`hell`、`blaze`、`end`、`trek`、`wings`、`dragon`、`will`、`bow`
- **go、nether、magic**：`go`、`nether`、`magic`、`dig`、`hunt`、`reclaim`、`swim`
- **see、ranch、forage**：`see`、`ranch`、`forage`、`fish`、`villager`
- **build、estate、north**：`build`、`estate`、`north`、`loft`
- **mood、talk、gab**：`mood`、`talk`、`gab`、`words`
- **web、main、again**：`web`、`main`、`again`、`pack`
- **單獨的檔案**：`lib`、`scenes`

## 想不到的關係

這兩個檔不同群，中間只有這一條。

- `manor::settle` → `daily::claim`：站在家裡：時間到了就領今天的獎勵
- `brawl::track` → `words::beast`：怪物的中文名字，不認得就說「那個東西」
- `wings::plugin` → `swim::paddle`：每個 tick 在移動之前：該趴平游就設成衝刺，照看的方向上浮或下潛
- `fell::seedlings` → `smith::hungry`：有金子卻沒蘋果，砍橡樹的時候多打一點樹葉
- `play::game` → `villager::step`：附近有沒看過的村民就過去換一次。lack 是蓋東西缺的原料，need 是設計圖上還沒放的每一塊。回傳有沒有做，做了的話人會移動
- `web::now` → `deed::count`：給畫面看：有幾個領地
- `web::now` → `reclaim::left`：地面上和地底各還有幾個沒收回來
- `boxes::put` → `lucky::needed`：這把鑰匙在家裡用得到，不要收進箱子。看不到抽獎箱的時候先當成用得到

## 互相呼叫的檔案

兩邊都用到對方，改一邊要看另一邊。連最多的六對，一共 75 對。

- `act` 和 `see`：66 條
- `act` 和 `build`：63 條
- `farm` 和 `see`：57 條
- `go` 和 `see`：57 條
- `build` 和 `manor`：42 條
- `act` 和 `nether`：38 條

## 規則和程式的對應（推測）

看 `tip/rules.md` 的每一節和哪些檔的說明用字最像。

- 每一步的順序：`ticket`
- 保命：`brawl`、`magic`、`act`
- 食物：`forage`
- 火把和木炭：`light`
- 練等級：`points`
- 地底狩獵點：`hunt`
- 養動物：`ranch`
- 進地獄的準備：`nether`、`dig`
- 地獄和終界：`blaze`
- 種田：`farm`
- 帝國：`build`、`coin`、`act`
- OS 和心情：`talk`、`mood`
- 走路和游泳：`go`
- 還做不到的事：`pack`
- 一場怎麼算：`chart`

## 可以問的問題

1. 為什麼 `act` 連到 57 個檔？要不要拆開？
2. `act` 和 `see` 互相呼叫，能不能只留一個方向？
3. `manor::settle` 為什麼要用 `daily::claim`？
4. `play::game`、`act::block`、`menu::look` 很多地方在用，但沒寫說明，它們做什麼？
5. 有 163 個函式找不到誰在用（可能是函式庫呼叫的，或用我認不出的寫法），像 `life::Yard::left_blocks`、`life::Yard::best`、`life::Yard::danger`，還需要嗎？
6. `again`、`anvil`、`beacon`、`bed`、`bloom` 對不到規則的哪一節，規則漏寫了嗎？
