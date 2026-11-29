# SwiftBopo輸入法（Windows 10/11 注音輸入法）

將手機版 **Gboard 繁體中文注音輸入法** 的核心打字體驗完整移植至 Windows 10/11 實體鍵盤：

- **免按一聲無聲調連打**：無須按空白鍵輸入一聲，直接連續輸入注音（如 `ㄉㄚㄐㄧㄚㄏㄠ` → `大家好`、`ㄐㄧㄣㄊㄧㄢㄊㄧㄢㄑㄧㄓㄣㄏㄠ` → `今天天氣真好`）。
- **首音簡拼與混拼**：支援只打聲母/首碼（如 `ㄉㄐㄏ` → `大家好`、`ㄅㄏㄧㄙ` → `不好意思`、`ㄊㄐㄉ` → `台積電`），以及完整音與簡拼混打（如 `ㄉㄚㄐㄏ`）。
- **雙軌遞進選詞 + 整句預測 + 任一方向鍵選字**：第 1 候選為整句最佳預測，第 2～9 候選為開頭字詞；打字時按**任一方向鍵（`←`、`→`、`↑`、`↓`）** 立即進入選字模式（可使用方向鍵移動、`1`～`9` 直選或 `空白鍵`/`Enter` 確認，選取開頭詞後自動對剩餘注音重新預測）。
- **智慧雙模空白鍵**：預設空白鍵直接確認第一候選詞上屏（手機版手感），系統匣選單可一鍵切換為傳統大千「空白鍵標記一聲」模式。
- **中英免切換混輸**：注音模式下直接輸入常見英文/專有名詞（如 `Google`、`LINE`、`Gboard`、`GitHub`、`iPhone`）；組字中途輕按 `Shift` 直接將已打按鍵以英文上屏並切換英文模式；按 `Ctrl + Enter` 可直接將組字中的注音符號上屏（單打或連打注音如 `ㄅ`、`ㄏㄏ`、`ㄅㄆㄇㄈ`）。
- **模糊音與鄰近鍵容錯**：支援台灣常見模糊音（`ㄢ↔ㄤ`、`ㄣ↔ㄥ`、`ㄓ↔ㄗ`、`ㄔ↔ㄘ`、`ㄕ↔ㄙ`）與大千實體鍵盤誤觸相鄰鍵自動修正。
- **現代 Direct2D 懸浮選字窗**：跟隨游標、支援 Windows 深/淺色主題與自訂配色、按 `Tab` 或 `↓` 展開 2D 多列網格視圖，並支援按 `F1～F6` 或滑鼠點擊聲調篩選鈕進行事後聲調篩選。
- **現代化三頁式設定中心（v1.1.0 新增）**：雙擊系統匣圖示、右鍵選單「開啟設定視窗...」、開始功能表「SwiftBopo輸入法設定」或執行 `zhuyin-server.exe --settings` 即可開啟，所有變更即時生效並自動儲存：
  - **一般設定**：智慧空白鍵、括號自動成對、啟動時預設中／英文模式、每頁候選字數（`5～9`）、鄰近鍵智慧容錯與 8 組模糊音獨立開關（`ㄢ↔ㄤ`、`ㄣ↔ㄥ`、`ㄓ↔ㄗ`、`ㄔ↔ㄘ`、`ㄕ↔ㄙ`、`ㄋ↔ㄌ`、`ㄈ↔ㄏ`、`ㄖ↔ㄌ`）、動態詞頻自學習管理（開關／立即儲存／清除記錄）及 Windows 登入自動啟動開關。
  - **自訂優先字詞（`1～9` 優先等級）**：輸入字詞自動反向查音（支援手動修改注音符號或大千鍵盤碼）並指定優先度 `1`（最優先）～`9`；自訂詞於選字清單置頂排列並於長句連打自動加權採用，同時支援關鍵字即時篩選、快速調序與 JSON / TSV 匯入匯出（儲存於 `%LOCALAPPDATA%\SwiftBopo\custom_words.json`）。
  - **外觀與即時預覽**：內建選字視窗即時預覽卡片，支援跟隨系統／深色／淺色與 6 組精選主題範本（經典深藍、清爽白晝、極夜石墨、櫻花粉霧、森林薄荷、暖陽琥珀）、核心 6 色系統調色盤與 `#RRGGBB` 色碼自訂、字體大小縮放（`85%～135%`）及視窗不透明度（`70%～100%`）調整。
- **智慧標點符號**：`[` `]` `'` 直出 `「」`（自動成對並游標置中）、`」`、`、`；`Shift` / `Ctrl` + `, . / ;` 輸出全形 `， 。 ？ ： ；`；數字後小數點（如 `3.14`）自動轉半形；按 `` ` `` 開啟完整全形符號選單。
- **Client-Server IPC 熱更新架構**：超輕量 Windows TSF DLL (`zhuyin-tsf-dll`) 僅負責按鍵與游標轉發，核心引擎、詞庫與 UI 全位於常駐背景伺服器 (`zhuyin-server`)，修改引擎無須登出 Windows。

---

## 快速開始

### 1. 建置二進位詞庫 (`data/compiled/zhuyin.bin`)

使用開源台灣注音基礎詞庫 + 現代台灣詞庫與中英混輸詞表快速建置：

```powershell
.\scripts\fetch_gboard_packs.ps1 -DownloadBaseLexicon -Build
```

若手邊有新版 **Gboard APK** 或從 Android / AVD 匯出的 **Gboard Superpacks (`hmm` / `delight5`)**：

```powershell
# 檢視與擷取 Gboard APK
.\scripts\fetch_gboard_packs.ps1 -FromApk "data\raw_gboard\gboard.apk" -Build

# 或從已 root 的 Android 裝置 / AVD 模擬器透過 adb 直接拉取
.\scripts\fetch_gboard_packs.ps1 -FromAdb -Build
```

### 2. 執行獨立模擬測試台（免系統管理員、免註冊 TSF）

```powershell
# 執行自動化台灣語料準確率與延遲評測集
cargo run --release -p zhuyin-sandbox -- benchmark

# 啟動即時 Direct2D 懸浮選字窗 GUI 模擬測試台（直接體驗完整打字、網格展開與聲調篩選）
cargo run --release -p zhuyin-sandbox -- gui

# 啟動終端機互動式解碼除錯 REPL
cargo run --release -p zhuyin-sandbox -- cli
```

### 3. 使用正式安裝包（推薦一般使用者）

執行打包腳本即可產出單一執行檔 Windows 安裝程式與免安裝綠色版：

```powershell
.\scripts\build_installer.ps1
```

產出位於 `dist\` 目錄：
- **`dist\SwiftBopo-Setup-x64.exe`**：單檔圖形化 Windows 安裝程式（內含 UAC 權限請求、16 萬詞條詞庫、自動註冊 TSF 輸入法、開機自啟、開始功能表捷徑，以及 Windows「應用程式與功能」解除安裝登錄；亦支援 `--silent` / `--uninstall` 參數）。
- **`dist\SwiftBopo-v1.1.0-win64-portable.zip`**：免系統管理員綠色試用包，解壓後直接雙擊 `zhuyin-sandbox.exe` 即可體驗完整打字與 Direct2D 選字視窗。

### 4. 開發者手動安裝與熱更新（需系統管理員權限）

```powershell
# 編譯並註冊 TSF DLL + 啟動背景 zhuyin-server
.\scripts\install_dev.ps1

# 開發期間修改引擎或 UI 後，免登出 Windows 熱更新背景伺服器
.\scripts\reload_server.ps1

# 解除安裝 TSF DLL
.\scripts\uninstall_dev.ps1
```
