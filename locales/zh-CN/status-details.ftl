### App interface.

status-waiting-transfer = 正在等待传输完成添加到“喜欢的音乐”...
status-playlist-created = 播放列表已创建
status-playlist-added = 已添加到播放列表
status-added-playlists =
    { $count ->
        [one] 已添加到播放列表
       *[other] 已添加到 { $count } 个播放列表
    }
status-removed-playlists =
    { $count ->
        [one] 已从播放列表中移除
       *[other] 已从 { $count } 个播放列表中移除
    }
status-playlist-updated = 播放列表已更新
status-playlists-updated = 播放列表已更新
status-picture-unreadable = 无法读取该图片。请尝试 JPEG、PNG 或 WebP。
status-playlist-sorted = 播放列表已排序
status-playlist-sort-failed = 无法对播放列表进行排序
status-library-saved = 已保存到库
status-library-removed = 已从库中删除
status-speed-dial-pinned = 已固定到再听一遍
status-speed-dial-unpinned = 已从再听一遍取消固定
status-unsubscribed = 取消订阅
status-subscribe-failed = 无法订阅
status-unsubscribe-failed = 无法取消订阅
status-removed-liked = 从喜欢的歌曲中删除
status-download-already = 已下载
status-age-restricted = 有年龄限制
status-upload-premium = 上传的歌曲目前在此应用中需要 YouTube Music Premium
# { $shown } is { $count } written short: "1.2M".
status-plays = { $shown } 次播放
status-subscribers = { $shown } 位订阅者
status-monthly-audience = { $count ->
    [one] { $shown } 位月度听众
   *[other] { $shown } 位月度听众
    }
discord-view-artist = 查看艺术家
discord-view-album = 查看相册
status-settings-exported = 设置已导出
status-settings-export-failed = 无法导出设置：{ $error }
status-settings-imported = 设置已导入。正在重新启动…
status-settings-not-a-settings-file = 这不是本应用的设置文件，或文件已损坏。没有做任何更改。
status-settings-from-newer-app = 这些设置来自更新版本的应用。请先更新应用。没有做任何更改。
status-settings-file-empty = 该设置文件里没有任何设置。没有做任何更改。
status-settings-file-unreadable = 无法读取该文件。没有做任何更改。
status-settings-bad-value = 该设置文件里有应用无法用于“{ $setting }”的值。没有做任何更改。
