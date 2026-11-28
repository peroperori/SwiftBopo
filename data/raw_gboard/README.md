# Gboard 注音語言包原始檔案目錄

請將以下任一來源檔案放置於此目錄，再執行 `zhuyin-dict-builder` 編譯為引擎專用的 `mmap` 二進位詞庫 (`data/compiled/zhuyin.bin`)：

1. **Gboard Android APK**（例如 `com.google.android.inputmethod.latin*.apk`）
   - 支援自動掃描 APK 內的 `assets/`、`res/raw/` 與 Superpacks manifest 設定。
2. **Gboard Superpacks 語言包檔案**（從 Android 裝置或模擬器 `/data/data/com.google.android.inputmethod.latin/files/superpacks/` 與 `files/hmm/` 匯出）
   - 繁中注音資料包（`zh_tw` / `zhuyin` / `hmm` 相關 `.zip` / `.pak` / `.dict` / `.bin`）
   - 英文混輸資料包（`delight5` / `en_us` 詞表）
3. **或使用 `scripts/fetch_gboard_packs.ps1` 輔助擷取 / 匯入開源台灣注音詞庫作為基礎底座**。
