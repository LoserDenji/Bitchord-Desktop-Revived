### App interface.

status-waiting-transfer = Aktarımın Beğenilen Müzik'e eklenmesinin tamamlanması bekleniyor…
status-playlist-created = Oynatma listesi oluşturuldu
status-playlist-added = Çalma listesine eklendi
status-added-playlists =
    { $count ->
        [one] Çalma listesine eklendi
       *[other] { $count } çalma listesine eklendi
    }
status-removed-playlists =
    { $count ->
        [one] Çalma listesinden kaldırıldı
       *[other] { $count } çalma listesinden kaldırıldı
    }
status-playlist-updated = Oynatma listesi güncellendi
status-playlists-updated = Çalma listeleri güncellendi
status-picture-unreadable = Bu resim okunamadı. JPEG, PNG veya WebP deneyin.
status-playlist-sorted = Oynatma listesi sıralandı
status-playlist-sort-failed = Çalma listesi sıralanamadı
status-library-saved = Kitaplığa kaydedildi
status-library-removed = Kitaplıktan kaldırıldı
status-speed-dial-pinned = Tekrar dinle'ye sabitlendi
status-speed-dial-unpinned = Tekrar dinle sabitlemesi kaldırıldı
status-unsubscribed = Abonelikten çıkıldı
status-subscribe-failed = Abone olunamadı
status-unsubscribe-failed = Abonelikten çıkılamadı
status-removed-liked = Beğenilen şarkılardan kaldırıldı
status-download-already = Zaten indirildi
status-age-restricted = yaş sınırlaması var
status-upload-premium = yüklenen şarkılar bu uygulamada şimdilik YouTube Music Premium gerektiriyor
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } çalma
   *[other] { $shown } çalma
}
status-subscribers = { $count ->
    [one] { $shown } abone
   *[other] { $shown } abone
}
status-monthly-audience = { $count ->
    [one] { $shown } aylık dinleyici
   *[other] { $shown } aylık dinleyici
    }
discord-view-artist = Sanatçıyı görüntüle
discord-view-album = Albümü görüntüle
status-settings-exported = Ayarlar dışa aktarıldı
status-settings-export-failed = Ayarlar dışa aktarılamadı: { $error }
status-settings-imported = Ayarlar içe aktarıldı. Yeniden başlatılıyor…
status-settings-not-a-settings-file = Bu, bu uygulamadan bir ayar dosyası değil veya bozulmuş. Hiçbir şey değiştirilmedi.
status-settings-from-newer-app = Bu ayarlar uygulamanın daha yeni bir sürümünden. Önce güncelleyin. Hiçbir şey değiştirilmedi.
status-settings-file-empty = Bu ayar dosyasında ayar yok. Hiçbir şey değiştirilmedi.
status-settings-file-unreadable = Bu dosya okunamadı. Hiçbir şey değiştirilmedi.
status-settings-bad-value = Bu ayar dosyasında uygulamanın “{ $setting }” için kullanamayacağı bir değer var. Hiçbir şey değiştirilmedi.
