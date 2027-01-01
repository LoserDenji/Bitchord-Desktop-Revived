### App interface.

status-waiting-transfer = 正在等待轉移完成、加入喜歡的音樂…
status-playlist-created = 已建立播放清單
status-playlist-added = 已加入播放清單
status-added-playlists =
    { $count ->
        [one] 已加入播放清單
       *[other] 已加入 { $count } 個播放清單
    }
status-removed-playlists =
    { $count ->
        [one] 已從播放清單移除
       *[other] 已從 { $count } 個播放清單移除
    }
status-playlist-updated = 已更新播放清單
status-playlists-updated = 已更新播放清單
status-picture-unreadable = 讀不到這張圖片。請用 JPEG、PNG 或 WebP。
status-playlist-sorted = 已排序播放清單
status-playlist-sort-failed = 無法排序這個播放清單
status-library-saved = 已儲存到媒體庫
status-library-removed = 已從媒體庫移除
status-speed-dial-pinned = 已釘選到再聽一次
status-speed-dial-unpinned = 已從再聽一次取消釘選
status-unsubscribed = 已取消訂閱
status-subscribe-failed = 無法訂閱
status-unsubscribe-failed = 無法取消訂閱
status-removed-liked = 已從喜歡的音樂移除
status-download-already = 已經下載過了
status-age-restricted = 有年齡限制
status-upload-premium = 上傳的歌目前在這個應用程式裡需要 YouTube Music Premium
# { $shown } is { $count } written short: "1.2M".
status-plays = { $shown } 次播放
status-subscribers = { $shown } 位訂閱者
status-monthly-audience = { $count ->
    [one] { $shown } 位每月聽眾
   *[other] { $shown } 位每月聽眾
    }
discord-view-artist = 查看藝人
discord-view-album = 查看專輯
status-settings-exported = 已匯出設定
status-settings-export-failed = 無法匯出設定：{ $error }
status-settings-imported = 已匯入設定。正在重新啟動…
status-settings-not-a-settings-file = 那不是這個應用程式的設定檔，或檔案壞了。什麼都沒改。
status-settings-from-newer-app = 那些設定來自比較新的應用程式。請先更新。什麼都沒改。
status-settings-file-empty = 那個設定檔裡沒有任何設定。什麼都沒改。
status-settings-file-unreadable = 讀不到那個檔案。什麼都沒改。
status-settings-bad-value = 那個設定檔裡有應用程式不能拿來用在「{ $setting }」的值。什麼都沒改。
