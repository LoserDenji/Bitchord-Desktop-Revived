### App interface.

status-waiting-transfer = Warte auf die Übertragung zu den gelikten Titeln…
status-playlist-created = Playlist erstellt
status-playlist-added = Zur Playlist hinzugefügt
status-added-playlists =
    { $count ->
        [one] Zur Playlist hinzugefügt
       *[other] Zu { $count } Playlists hinzugefügt
    }
status-removed-playlists =
    { $count ->
        [one] Aus Playlist entfernt
       *[other] Aus { $count } Playlists entfernt
    }
status-playlist-updated = Playlist aktualisiert
status-playlists-updated = Playlists aktualisiert
status-picture-unreadable = Das Bild konnte nicht gelesen werden. Versuche ein JPEG, PNG oder WebP.
status-playlist-sorted = Playlist sortiert
status-playlist-sort-failed = Playlist konnte nicht sortiert werden
status-library-saved = In der Mediathek gespeichert
status-library-removed = Aus der Mediathek entfernt
status-speed-dial-pinned = An „Erneut anhören“ angeheftet
status-speed-dial-unpinned = Von „Erneut anhören“ gelöst
status-unsubscribed = Abo beendet
status-subscribe-failed = Abonnieren fehlgeschlagen
status-unsubscribe-failed = Abo konnte nicht beendet werden
status-removed-liked = Aus gelikten Titeln entfernt
status-download-already = Bereits heruntergeladen
status-age-restricted = altersbeschränkt
status-upload-premium = hochgeladene Titel brauchen in dieser App vorerst YouTube Music Premium
# { $shown } is { $count } written short: "1.2M".
status-plays = { $count ->
    [one] { $shown } Wiedergabe
   *[other] { $shown } Wiedergaben
}
status-subscribers = { $count ->
    [one] { $shown } Abonnent
   *[other] { $shown } Abonnenten
}
status-monthly-audience = { $count ->
    [one] { $shown } monatlicher Hörer
   *[other] { $shown } monatliche Hörer
    }
discord-view-artist = Zum Interpreten
discord-view-album = Zum Album
status-settings-exported = Einstellungen exportiert
status-settings-export-failed = Die Einstellungen konnten nicht exportiert werden: { $error }
status-settings-imported = Einstellungen importiert. Neustart…
status-settings-not-a-settings-file = Das ist keine Einstellungsdatei dieser App, oder sie ist beschädigt. Nichts wurde geändert.
status-settings-from-newer-app = Diese Einstellungen stammen von einer neueren Version der App. Aktualisiere sie zuerst. Nichts wurde geändert.
status-settings-file-empty = Diese Einstellungsdatei enthält keine Einstellungen. Nichts wurde geändert.
status-settings-file-unreadable = Diese Datei konnte nicht gelesen werden. Nichts wurde geändert.
status-settings-bad-value = Diese Einstellungsdatei hat einen Wert, den die App für „{ $setting }“ nicht verwenden kann. Nichts wurde geändert.
