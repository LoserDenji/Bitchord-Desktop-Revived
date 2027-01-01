### App interface.

status-waiting-transfer = Ожидание, пока перенос закончит добавление понравившихся…
status-playlist-created = Плейлист создан
status-playlist-added = Добавлено в плейлист
status-added-playlists = { $count ->
    [one] Добавлено в плейлист
    [few] Добавлено в { $count } плейлиста
    [many] Добавлено в { $count } плейлистов
   *[other] Добавлено в { $count } плейлиста
    }
status-removed-playlists = { $count ->
    [one] Удалено из плейлиста
    [few] Удалено из { $count } плейлистов
    [many] Удалено из { $count } плейлистов
   *[other] Удалено из { $count } плейлиста
    }
status-playlist-updated = Плейлист обновлён
status-playlists-updated = Плейлисты обновлены
status-picture-unreadable = Не удалось прочитать изображение. Попробуйте JPEG, PNG или WebP.
status-playlist-sorted = Плейлист отсортирован
status-playlist-sort-failed = Не удалось отсортировать плейлист
status-library-saved = Сохранено в медиатеке
status-library-removed = Удалено из медиатеки
status-speed-dial-pinned = Закреплено в «Послушать снова»
status-speed-dial-unpinned = Откреплено из «Послушать снова»
status-unsubscribed = Подписка отменена
status-subscribe-failed = Не удалось подписаться
status-unsubscribe-failed = Не удалось отписаться
status-removed-liked = Убрано из понравившихся
status-download-already = Уже скачано
status-age-restricted = действует ограничение по возрасту
status-upload-premium = для загруженных треков в этом приложении пока нужен YouTube Music Premium
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } прослушивание
    [few] { $shown } прослушивания
    [many] { $shown } прослушиваний
   *[other] { $shown } прослушивания
}
status-subscribers = { $count ->
    [one] { $shown } подписчик
    [few] { $shown } подписчика
    [many] { $shown } подписчиков
   *[other] { $shown } подписчика
}
status-monthly-audience = { $count ->
    [one] { $shown } слушатель в месяц
    [few] { $shown } слушателя в месяц
    [many] { $shown } слушателей в месяц
   *[other] { $shown } слушателя в месяц
    }
discord-view-artist = К исполнителю
discord-view-album = К альбому
status-settings-exported = Настройки экспортированы
status-settings-export-failed = Не удалось экспортировать настройки: { $error }
status-settings-imported = Настройки импортированы. Перезапуск…
status-settings-not-a-settings-file = Это не файл настроек этого приложения или он повреждён. Ничего не изменено.
status-settings-from-newer-app = Эти настройки из более новой версии приложения. Сначала обновите его. Ничего не изменено.
status-settings-file-empty = В этом файле настроек нет настроек. Ничего не изменено.
status-settings-file-unreadable = Не удалось прочитать этот файл. Ничего не изменено.
status-settings-bad-value = В этом файле настроек есть значение, которое приложение не может использовать для «{ $setting }». Ничего не изменено.
